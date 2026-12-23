// usePairingClaimer
// Self-contained hook for the claimer (new device) pairing flow.
// After key exchange, restoration belongs to the runtime's restore operation;
// this hook only hands off to it and displays it in the pairing window.
// ================================================================

import { beginPairingRestore, logger } from "@/adapters";
import {
  backendError,
  PAIRING_INVALID_CODE,
  PAIRING_SESSION_EXPIRED,
  PAIRING_SIGNING_KEY_REQUIRED,
  PAIRING_UPDATE_REQUIRED,
  SYNC_IDENTITY_CHANGED,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_INVALID,
} from "@/lib/backend-error";
import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { syncService } from "../services/sync-service";
import { SyncError, SyncErrorCodes } from "../types";
import type { ClaimerSession } from "../types";
import { useRestoreOperation } from "./use-restore-operation";

type ClaimerPhase =
  | "idle"
  | "connecting"
  | "claimed"
  | "confirming"
  | "restoring"
  | "complete"
  | "error";

export type ClaimerStep =
  | "enter_code"
  | "connecting"
  | "waiting_keys"
  | "preparing"
  | "confirming"
  | "restoring"
  | "success"
  | "error";

const TERMINAL_PAIRING_SESSION_ERROR_CODES = new Set<string>([
  SYNC_PAIRING_SESSION_INVALID,
  SYNC_PAIRING_SESSION_EXPIRED,
  PAIRING_SESSION_EXPIRED,
  PAIRING_UPDATE_REQUIRED,
  PAIRING_SIGNING_KEY_REQUIRED,
  SYNC_IDENTITY_CHANGED,
  SyncErrorCodes.PAIRING_ENDED,
  SyncErrorCodes.PAIRING_EXPIRED,
]);

function isTerminalPairingError(err: unknown): boolean {
  const code = err instanceof SyncError ? err.code : backendError(err)?.errorCode;
  return code !== undefined && TERMINAL_PAIRING_SESSION_ERROR_CODES.has(code);
}

function pairingErrorState(err: unknown): string {
  const code = err instanceof SyncError ? err.code : backendError(err)?.errorCode;
  if (
    code === PAIRING_INVALID_CODE ||
    code === PAIRING_SESSION_EXPIRED ||
    code === SYNC_PAIRING_SESSION_EXPIRED ||
    code === PAIRING_UPDATE_REQUIRED ||
    code === PAIRING_SIGNING_KEY_REQUIRED
  ) {
    return code;
  }
  return err instanceof Error ? err.message : String(err);
}

export function usePairingClaimer() {
  const restore = useRestoreOperation();
  const [phase, setPhase] = useState<ClaimerPhase>("idle");
  const [session, setSession] = useState<ClaimerSession | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [canRetryConfirm, setCanRetryConfirm] = useState(false);

  // Guard against auto-proceed firing twice and late claim resolutions after cancel/unmount
  const autoProceedFired = useRef(false);
  const claimAttemptRef = useRef(0);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Poll for key bundle (decryption & validation happen strictly in Rust)
  const keyPoll = useQuery({
    queryKey: ["sync", "pairing", "key-poll", session?.handleId],
    queryFn: () => syncService.pollForKeyBundle(session!.handleId),
    enabled: phase === "claimed" && !!session,
    refetchInterval: (query) => {
      const data = query.state.data;
      if (
        data?.received ||
        data?.status === "expired" ||
        data?.status === "cancelled" ||
        isTerminalPairingError(query.state.error)
      ) {
        return false;
      }
      return 2000;
    },
    retry: false,
  });

  // One operation per profile: after handing off, the pairing window shows it,
  // including a new attempt started from this window.
  const operation = phase === "restoring" ? restore.operation : null;

  const step: ClaimerStep = useMemo(() => {
    if (phase === "error") return "error";
    if (phase === "complete") return "success";
    if (phase === "restoring") return operation ? "restoring" : "confirming";
    if (phase === "confirming") return "confirming";
    if (phase === "connecting") return "connecting";
    if (phase === "claimed") {
      if (
        keyPoll.error ||
        keyPoll.data?.status === "expired" ||
        keyPoll.data?.status === "cancelled"
      ) {
        return "error";
      }
      return keyPoll.data?.status === "approved" ? "preparing" : "waiting_keys";
    }
    return "enter_code";
  }, [phase, operation, keyPoll.error, keyPoll.data?.status]);

  const errorMessage = useMemo(() => {
    if (error) return error;
    if (keyPoll.error) {
      return keyPoll.error instanceof Error ? keyPoll.error.message : String(keyPoll.error);
    }
    if (keyPoll.data?.status === "cancelled") {
      return "Pairing was cancelled";
    }
    if (keyPoll.data?.status === "expired") {
      return SYNC_PAIRING_SESSION_EXPIRED;
    }
    return null;
  }, [error, keyPoll.error, keyPoll.data?.status]);

  const startRestoreForSession = useCallback(
    async (handleId: string) => {
      setError(null);
      setCanRetryConfirm(false);
      setPhase("confirming");
      try {
        logger.info("[usePairingClaimer] Keys received; completing pairing");
        const started = await beginPairingRestore(handleId);
        if (started === null) {
          setPhase("complete");
          return;
        }
        restore.settle(started);
        setPhase("restoring");
      } catch (err) {
        logger.error(`[usePairingClaimer] Pairing confirmation error: ${err}`);
        setCanRetryConfirm(!isTerminalPairingError(err));
        setError(pairingErrorState(err));
        setPhase("error");
      }
    },
    [restore],
  );

  // Auto-proceed: when the key bundle arrives in Rust, hand credential persistence,
  // cloud confirmation, and restoration directly to the runtime by opaque handle.
  useEffect(() => {
    if (phase !== "claimed") return;
    if (!keyPoll.data?.received || !session) return;
    if (autoProceedFired.current) return;
    autoProceedFired.current = true;

    void startRestoreForSession(session.handleId);
  }, [phase, keyPoll.data, session, startRestoreForSession]);

  const submitCode = useCallback(async (code: string) => {
    const attempt = ++claimAttemptRef.current;
    logger.info(`[usePairingClaimer] Submitting code`);
    setError(null);
    setCanRetryConfirm(false);
    autoProceedFired.current = false;
    setPhase("connecting");
    try {
      const s = await syncService.claimPairingSession(code);
      if (attempt !== claimAttemptRef.current || !mountedRef.current) {
        // User cancelled or closed the wizard while claiming the code.
        void syncService.cancelPairing(s.handleId).catch(() => {});
        return;
      }
      logger.info(`[usePairingClaimer] Session claimed, pairingId=${s.pairingId}`);
      setSession(s);
      setPhase("claimed");
    } catch (err) {
      if (attempt !== claimAttemptRef.current || !mountedRef.current) return;
      logger.error(`[usePairingClaimer] Claim error: ${err}`);
      // Usually a mistyped or expired code: keep it on screen to fix.
      setError(pairingErrorState(err));
      setPhase("idle");
    }
  }, []);

  /** Before key exchange this abandons the pairing session. */
  const cancel = useCallback(async () => {
    claimAttemptRef.current += 1;
    if (phase !== "restoring" && session) {
      await syncService.cancelPairing(session.handleId).catch(() => {});
    }
    setSession(null);
    setPhase("idle");
    setError(null);
    setCanRetryConfirm(false);
    autoProceedFired.current = false;
  }, [session, phase]);

  const retry = useCallback(() => {
    if (session && keyPoll.data?.received && canRetryConfirm) {
      void startRestoreForSession(session.handleId);
      return;
    }

    claimAttemptRef.current += 1;
    setSession(null);
    setPhase("idle");
    setError(null);
    setCanRetryConfirm(false);
    autoProceedFired.current = false;
  }, [session, keyPoll.data?.received, canRetryConfirm, startRestoreForSession]);

  return {
    step,
    error: errorMessage,
    sas: session?.sas ?? null,
    operation,
    restore,
    submitCode,
    cancel,
    retry,
  };
}
