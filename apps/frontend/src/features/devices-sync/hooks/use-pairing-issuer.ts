// usePairingIssuer
// Self-contained hook for the issuer (trusted device) pairing flow.
// Polling via React Query. Step is derived.
// Replaces: usePairing hook + provider pairing actions.
// ================================================================

import { logger } from "@/adapters";
import {
  backendError,
  PAIRING_SIGNING_KEY_REQUIRED,
  PAIRING_UPDATE_REQUIRED,
  SYNC_IDENTITY_CHANGED,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_INVALID,
} from "@/lib/backend-error";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { syncService } from "../services/sync-service";
import { SyncError, SyncErrorCodes } from "../types";
import type { PairingSession, PairingStatus } from "../types";

type IssuerPhase = "idle" | "created" | "transferring" | "complete" | "error";

export type IssuerStep =
  | "idle"
  | "display_code"
  | "verify_sas"
  | "transferring"
  | "success"
  | "error"
  | "expired";

const TERMINAL_PAIRING_SESSION_ERROR_CODES = new Set<string>([
  SYNC_PAIRING_SESSION_INVALID,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_IDENTITY_CHANGED,
  PAIRING_UPDATE_REQUIRED,
  PAIRING_SIGNING_KEY_REQUIRED,
  SyncErrorCodes.PAIRING_ENDED,
  SyncErrorCodes.PAIRING_EXPIRED,
]);

function isTerminalPairingError(err: unknown): boolean {
  const code = err instanceof SyncError ? err.code : backendError(err)?.errorCode;
  return code !== undefined && TERMINAL_PAIRING_SESSION_ERROR_CODES.has(code);
}

function issuerErrorState(err: unknown): string {
  const code = err instanceof SyncError ? err.code : backendError(err)?.errorCode;
  if (
    code === PAIRING_UPDATE_REQUIRED ||
    code === PAIRING_SIGNING_KEY_REQUIRED ||
    code === SYNC_PAIRING_SESSION_INVALID ||
    code === SYNC_PAIRING_SESSION_EXPIRED ||
    code === SYNC_IDENTITY_CHANGED
  ) {
    return code;
  }
  return err instanceof Error ? err.message : String(err);
}

export function usePairingIssuer() {
  const queryClient = useQueryClient();
  const [phase, setPhase] = useState<IssuerPhase>("idle");
  const [session, setSession] = useState<PairingSession | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [needsRestore, setNeedsRestore] = useState(false);
  const [canRetryTransfer, setCanRetryTransfer] = useState(false);
  const startAttemptRef = useRef(0);
  const mountedRef = useRef(true);

  // Use mountedRef rather than bumping startAttemptRef in cleanup so React
  // Strict Mode's synchronous cleanup+remount preserves an in-flight startPairing(),
  // while genuine unmounts still cancel any late-arriving session.
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Poll for claimer connection (ECDH & SAS derivation happen in Rust)
  const claimerPoll = useQuery({
    queryKey: ["sync", "pairing", "claimer-poll", session?.handleId],
    queryFn: () => syncService.pollForClaimerConnection(session!.handleId),
    enabled: phase === "created" && !!session,
    refetchInterval: (query) => {
      const data = query.state.data;
      if (
        data?.status === "expired" ||
        data?.status === "cancelled" ||
        data?.status === "completed" ||
        isTerminalPairingError(query.state.error)
      ) {
        return false;
      }
      return 2000;
    },
    retry: false,
  });

  // Derive step from state
  const step: IssuerStep = useMemo(() => {
    if (phase === "error") return "error";
    if (phase === "complete") return "success";
    if (phase === "transferring") return "transferring";
    if (!session) return "idle";
    if (
      claimerPoll.data?.status === "expired" ||
      (session.expiresAt && new Date() > session.expiresAt)
    ) {
      return "expired";
    }
    if (claimerPoll.data?.status === "cancelled") return "error";
    if (isTerminalPairingError(claimerPoll.error)) return "error";
    if (claimerPoll.data?.claimed) return "verify_sas";
    if (claimerPoll.error) return "error";
    return "display_code";
  }, [phase, session, claimerPoll.data, claimerPoll.error]);

  // Derive error message
  const errorMessage = useMemo(() => {
    if (error) return error;
    if (claimerPoll.error) {
      return issuerErrorState(claimerPoll.error);
    }
    if (claimerPoll.data?.status === "cancelled") {
      return "Pairing was cancelled";
    }
    return null;
  }, [error, claimerPoll.error, claimerPoll.data?.status]);

  const startPairing = useCallback(async () => {
    const attempt = ++startAttemptRef.current;
    try {
      setError(null);
      setNeedsRestore(false);
      setCanRetryTransfer(false);
      const s = await syncService.createPairingSession();
      if (attempt !== startAttemptRef.current || !mountedRef.current) {
        // User cancelled or closed the wizard while the code was being generated.
        void syncService.cancelPairing(s.handleId).catch(() => {});
        return;
      }
      logger.info(`[usePairingIssuer] Session created: ${s.pairingId}`);
      setSession(s);
      setPhase("created");
    } catch (err) {
      if (attempt !== startAttemptRef.current || !mountedRef.current) return;
      logger.error(`[usePairingIssuer] startPairing error: ${err}`);
      setError(issuerErrorState(err));
      setPhase("error");
    }
  }, []);

  const runCompleteWithRecovery = useCallback(
    async (handleId: string, context: string) => {
      try {
        setError(null);
        setNeedsRestore(false);
        setCanRetryTransfer(false);
        setPhase("transferring");

        await syncService.completePairingWithTransfer(handleId);
        logger.info("[usePairingIssuer] Pairing completed successfully");
        setPhase("complete");
        queryClient.invalidateQueries({ queryKey: ["sync"] });
      } catch (err) {
        logger.error(`[usePairingIssuer] ${context} error: ${err}`);

        let statusIsTerminal = false;
        let terminalStatus: PairingStatus | null = null;
        // Lost-response recovery: check if pairing actually completed despite error
        try {
          const status = await syncService.getPairingStatus(handleId);
          if (status === "completed") {
            setPhase("complete");
            queryClient.invalidateQueries({ queryKey: ["sync"] });
            return;
          }
          if (status === "expired" || status === "cancelled") {
            statusIsTerminal = true;
            terminalStatus = status;
          }
        } catch (statusErr) {
          if (isTerminalPairingError(statusErr)) {
            statusIsTerminal = true;
          }
        }

        const errIsTerminal = isTerminalPairingError(err);
        setCanRetryTransfer(!errIsTerminal && !statusIsTerminal);

        const syncError = SyncError.from(err);
        if (terminalStatus === "cancelled") {
          setError("Pairing was cancelled");
        } else if (terminalStatus === "expired") {
          setError(SYNC_PAIRING_SESSION_EXPIRED);
        } else {
          setError(syncError.message);
        }
        setNeedsRestore(SyncError.needsSourceRestore(syncError));
        setPhase("error");
      }
    },
    [queryClient],
  );

  const confirmSAS = useCallback(async () => {
    if (!session || !claimerPoll.data?.claimed) return;
    await runCompleteWithRecovery(session.handleId, "confirmSAS");
  }, [session, claimerPoll.data, runCompleteWithRecovery]);

  const rejectSAS = useCallback(async () => {
    startAttemptRef.current += 1;
    if (session) {
      await syncService.cancelPairing(session.handleId).catch(() => {});
    }
    setSession(null);
    setPhase("idle");
    setError(null);
    setNeedsRestore(false);
    setCanRetryTransfer(false);
  }, [session]);

  const cancel = useCallback(async () => {
    startAttemptRef.current += 1;
    if (session) {
      await syncService.cancelPairing(session.handleId).catch(() => {});
    }
    setSession(null);
    setPhase("idle");
    setError(null);
    setNeedsRestore(false);
    setCanRetryTransfer(false);
  }, [session]);

  const reset = useCallback(async () => {
    // Retry the transfer only if the session is still alive and failed recoverably.
    if (phase !== "complete" && session && claimerPoll.data?.claimed && canRetryTransfer) {
      await runCompleteWithRecovery(session.handleId, "retry complete");
      return;
    }

    startAttemptRef.current += 1;
    setSession(null);
    setPhase("idle");
    setError(null);
    setNeedsRestore(false);
    setCanRetryTransfer(false);
  }, [phase, session, claimerPoll.data, canRetryTransfer, runCompleteWithRecovery]);

  return {
    step,
    error: errorMessage,
    needsRestore,
    sas: claimerPoll.data?.sas ?? null,
    isSubmitting: phase === "transferring",
    pairingCode: session?.code ?? null,
    expiresAt: session?.expiresAt ?? null,
    startPairing,
    confirmSAS,
    rejectSAS,
    cancel,
    reset,
  };
}
