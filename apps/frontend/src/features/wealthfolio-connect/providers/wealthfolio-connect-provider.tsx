import { profileAwareErrorMessage } from "@/features/profiles/error-messages";
import { Button } from "@wealthfolio/ui";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { StartupScreen } from "@/components/startup-screen";
import { getCurrentDeepLinks, isTauri, listenDeepLink, logger, openUrlInBrowser } from "@/adapters";
import { useAuth } from "@/context/auth-context";
import { getPlatform } from "@/hooks/use-platform";
import { CONNECT_ENABLED, CONNECT_OAUTH_CALLBACK_URL } from "@/lib/connect-config";
import { QueryKeys } from "@/lib/query-keys";
import { backendError, CONNECT_REBIND_REQUIRED } from "@/lib/backend-error";
import { useQueryClient } from "@tanstack/react-query";
import { createClient, type AuthError, Session, SupabaseClient, User } from "@supabase/supabase-js";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import {
  createProfilePkceStorage,
  launchProfileOAuth,
  beginProfileLogin,
  ownsProfileCallback,
} from "@/features/profiles/auth-bridge";
import { profileCommand } from "@/features/profiles/api";
import {
  clearSyncSession,
  getSyncSessionStatus,
  restoreSyncSession,
  storeSyncSession,
  verifySyncSessionMfa,
} from "../services/auth-service";
import { getUserInfo } from "../services/broker-service";
import type { UserInfo } from "../types";
import { parseAuthCallbackUrl } from "../lib/auth-callback";
import { hasBrokerSync, isSubscriptionStatusActive } from "../lib/plan-capabilities";
import {
  hasVerifiedTotpFactor,
  isMfaCodeRejected,
  isMfaRequiredError,
  isSavedLoginGone,
} from "../lib/mfa";

// Auth configuration - these are public/publishable keys (safe for client-side)
// Can be overridden via environment variables: CONNECT_AUTH_URL and CONNECT_AUTH_PUBLISHABLE_KEY
const AUTH_URL = (import.meta.env.CONNECT_AUTH_URL as string) || "https://auth.wealthfolio.app";
const AUTH_PUBLISHABLE_KEY =
  (import.meta.env.CONNECT_AUTH_PUBLISHABLE_KEY as string) ||
  "sb_publishable_ZSZbXNtWtnh9i2nqJ2UL4A_NV8ZVutd";

// Deep-link URL for desktop callbacks (custom URL scheme)
const DESKTOP_DEEP_LINK_URL = "wealthfolio://auth/callback";

// Web redirect URL for OAuth and magic link
const getWebRedirectUrl = () => {
  return `${window.location.origin}/auth/callback`;
};

// For OAuth on desktop, we use a hosted callback page that redirects to the deep link
// This is necessary because browsers block direct navigation to custom URL schemes
// Uses env variable in dev, falls back to production URL for bundled builds
const HOSTED_OAUTH_CALLBACK_URL = CONNECT_OAUTH_CALLBACK_URL;

const parseConfiguredAuthCallbackUrl = (url: string) =>
  parseAuthCallbackUrl(url, { hostedCallbackUrl: HOSTED_OAUTH_CALLBACK_URL });

const PROCESSED_AUTH_CODE_TTL_MS = 10 * 60 * 1000;
const MAX_PROCESSED_AUTH_CODES = 20;
const USER_INFO_RATE_LIMIT_BACKOFF_MS = 60_000;

type PostLoginSyncSource =
  | "auth-callback"
  | "email-sign-in"
  | "email-sign-up"
  | "otp"
  | "mfa"
  | "subscription-activated";

/** Where a session that still needs the authenticator code came from. */
type MfaChallenge =
  // A new login; nothing is stored until the code step succeeds.
  | { kind: "sign-in"; source: PostLoginSyncSource }
  // The saved session; the backend keeps it while the code step is open.
  | { kind: "restore" };

interface PostLoginSyncRequest {
  id: string;
  userId: string;
  createdAt: number;
  source: PostLoginSyncSource;
}

interface WealthfolioConnectContextValue {
  isEnabled: boolean;
  isConnected: boolean;
  isInitializing: boolean;
  isSessionUnavailable: boolean;
  retrySession: () => Promise<void>;
  isLoading: boolean;
  isLoadingUserInfo: boolean;
  isUserInfoRateLimited: boolean;
  user: User | null;
  session: Session | null;
  teamId: string | null;
  userInfo: UserInfo | null;
  postLoginSyncRequest: PostLoginSyncRequest | null;
  error: string | null;
  /** A sign-in or the saved session waits for the authenticator code before it connects. */
  mfaChallenge: MfaChallenge["kind"] | null;
  /** The cloud API asked the connected session for the authenticator code (sync paused). */
  isMfaRequired: boolean;
  /** The saved login was ended by the auth server, not by signing out here. */
  sessionEnded: boolean;
  signInWithEmail: (email: string, password: string) => Promise<void>;
  signUpWithEmail: (email: string, password: string) => Promise<void>;
  signInWithOAuth: (provider: "google" | "apple" | "github") => Promise<void>;
  signInWithMagicLink: (email: string) => Promise<void>;
  verifyOtp: (email: string, token: string) => Promise<void>;
  signOut: () => Promise<void>;
  clearError: () => void;
  refetchUserInfo: () => Promise<void>;
  consumePostLoginSyncRequest: (requestId: string) => void;
  /** Completes the pending code step, or steps up the connected session. */
  verifyMfaCode: (code: string) => Promise<void>;
  /** "Sign out" from the code step. */
  cancelMfaChallenge: () => Promise<void>;
  reportMfaRequired: () => void;
  /** Reads whether the account has two-factor authentication on. */
  fetchMfaEnabled: () => Promise<boolean>;
}

const WealthfolioConnectContext = createContext<WealthfolioConnectContextValue | undefined>(
  undefined,
);

// Disabled context value - used when CONNECT_ENABLED is false
// All methods are no-ops that return resolved promises
const disabledContextValue: WealthfolioConnectContextValue = {
  isEnabled: false,
  isConnected: false,
  isInitializing: false,
  isSessionUnavailable: false,
  retrySession: async () => {},
  isLoading: false,
  isLoadingUserInfo: false,
  isUserInfoRateLimited: false,
  user: null,
  session: null,
  teamId: null,
  userInfo: null,
  postLoginSyncRequest: null,
  error: null,
  mfaChallenge: null,
  isMfaRequired: false,
  sessionEnded: false,
  signInWithEmail: async () => {},
  signUpWithEmail: async () => {},
  signInWithOAuth: async () => {},
  signInWithMagicLink: async () => {},
  verifyOtp: async () => {},
  signOut: async () => {},
  clearError: () => {},
  refetchUserInfo: async () => {},
  consumePostLoginSyncRequest: () => {},
  verifyMfaCode: async () => {},
  cancelMfaChallenge: async () => {},
  reportMfaRequired: () => {},
  fetchMfaEnabled: async () => false,
};

function getAuthStorageKey(supabaseUrl: string): string {
  try {
    const hostname = new URL(supabaseUrl).hostname;
    const projectRef = hostname.split(".")[0];
    return `sb-${projectRef}-auth-token`;
  } catch {
    return "sb-auth-token";
  }
}

// Create a Supabase client with custom storage for persistent auth
const createSupabaseClient = () => {
  const storageKey = getAuthStorageKey(AUTH_URL);
  return createClient(AUTH_URL, AUTH_PUBLISHABLE_KEY, {
    auth: {
      storageKey,
      storage: createProfilePkceStorage(storageKey),
      flowType: "pkce",
      autoRefreshToken: false,
      // Must be true for auth-js to use the provided `storage` (PKCE code_verifier lives there).
      // Our custom storage keeps sessions in-memory (non-persistent) while allowing PKCE to work
      // across full-page redirects.
      persistSession: true,
      detectSessionInUrl: false, // We handle URL parsing manually
    },
  });
};

// Internal provider used when Connect is enabled
function EnabledWealthfolioConnectProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient();
  const { t } = useTranslation();
  const { isAuthenticated } = useAuth();
  const [isInitializing, setIsInitializing] = useState(true);
  const [isSessionUnavailable, setIsSessionUnavailable] = useState(false);
  const restoreRef = useRef<() => Promise<void>>(async () => {});
  const retrySession = useCallback(() => restoreRef.current(), []);
  const [isLoading, setIsLoading] = useState(false);
  const [isLoadingUserInfo, setIsLoadingUserInfo] = useState(false);
  const [user, setUser] = useState<User | null>(null);
  const [session, setSessionState] = useState<Session | null>(null);
  const sessionRef = useRef<Session | null>(null);
  const sessionGenerationRef = useRef(0);
  const syncAccessRef = useRef<string | null>(null);
  const userInfoRequestRef = useRef(0);
  const userInfoInFlightRef = useRef<{ generation: number; promise: Promise<void> } | null>(null);
  const userInfoRetryAtRef = useRef(0);
  const userInfoRateLimitMessageRef = useRef<string | null>(null);
  const [userInfoRetryAt, setUserInfoRetryAt] = useState(0);
  const authTransitionRef = useRef<Promise<unknown>>(Promise.resolve());
  const [userInfo, setUserInfo] = useState<UserInfo | null>(null);
  const [mfaChallenge, setMfaChallengeState] = useState<MfaChallenge | null>(null);
  const mfaChallengeRef = useRef<MfaChallenge | null>(null);
  const [isMfaRequired, setIsMfaRequiredState] = useState(false);
  const isMfaRequiredRef = useRef(false);
  const mfaProbeRef = useRef(false);
  const [sessionEnded, setSessionEnded] = useState(false);
  // Counts installed logins, so a late check can't clear a newer one.
  const loginGenerationRef = useRef(0);
  // A new login, verified with its code, that the backend hasn't accepted yet
  // (e.g. broker sync was running). Retrying the handoff saves another code.
  const verifiedPendingRef = useRef<Session | null>(null);

  const setIsMfaRequired = useCallback((next: boolean) => {
    isMfaRequiredRef.current = next;
    setIsMfaRequiredState(next);
  }, []);

  const setMfaChallenge = useCallback((next: MfaChallenge | null) => {
    // A verified session waiting for its handoff belongs to the old challenge only.
    verifiedPendingRef.current = null;
    mfaChallengeRef.current = next;
    setMfaChallengeState(next);
  }, []);

  const setSession = useCallback((next: Session | null) => {
    if (sessionRef.current?.user.id !== next?.user.id) {
      setUserInfo(null);
      userInfoRetryAtRef.current = 0;
      userInfoRateLimitMessageRef.current = null;
      setUserInfoRetryAt(0);
    }
    sessionRef.current = next;
    setIsSessionUnavailable(false);
    // A new or stepped-up session replaces any pending code step.
    verifiedPendingRef.current = null;
    mfaChallengeRef.current = null;
    setMfaChallengeState(null);
    isMfaRequiredRef.current = false;
    setIsMfaRequiredState(false);
    if (next) {
      loginGenerationRef.current += 1;
      setSessionEnded(false);
    }
    syncAccessRef.current = null;
    sessionGenerationRef.current += 1;
    userInfoRequestRef.current += 1;
    setSessionState(next);
  }, []);

  // Serialize credential-changing operations, including mobile OAuth callbacks.
  const runAuthTransition = useCallback(<T,>(operation: () => Promise<T>): Promise<T> => {
    const next = authTransitionRef.current.then(operation, operation);
    authTransitionRef.current = next.then(
      () => undefined,
      () => undefined,
    );
    return next;
  }, []);
  const [postLoginSyncRequest, setPostLoginSyncRequest] = useState<PostLoginSyncRequest | null>(
    null,
  );
  const [error, setError] = useState<string | null>(null);
  const [confirmingRebind, setConfirmingRebind] = useState(false);
  const rebindDecisionRef = useRef<((accepted: boolean) => void) | null>(null);
  const decideRebind = useCallback((accepted: boolean) => {
    const resolve = rebindDecisionRef.current;
    rebindDecisionRef.current = null;
    setConfirmingRebind(false);
    resolve?.(accepted);
  }, []);
  useEffect(
    () => () => {
      // Leaving/locking the profile must never accept a pending account change.
      rebindDecisionRef.current?.(false);
      rebindDecisionRef.current = null;
    },
    [],
  );

  const supabaseRef = useRef<SupabaseClient | null>(null);
  const processedAuthCodesRef = useRef<Map<string, number>>(new Map());
  const postLoginSyncRequestSequenceRef = useRef(0);

  // Initialize Supabase client
  supabaseRef.current ??= createSupabaseClient();

  const supabase = supabaseRef.current;

  const clearProcessedAuthCodes = useCallback(() => {
    processedAuthCodesRef.current.clear();
  }, []);

  const rememberAuthCodeIfNew = useCallback((code: string) => {
    const now = Date.now();
    const processedAuthCodes = processedAuthCodesRef.current;

    for (const [processedCode, processedAt] of processedAuthCodes) {
      if (now - processedAt > PROCESSED_AUTH_CODE_TTL_MS) {
        processedAuthCodes.delete(processedCode);
      }
    }

    if (processedAuthCodes.has(code)) {
      return false;
    }

    processedAuthCodes.set(code, now);
    while (processedAuthCodes.size > MAX_PROCESSED_AUTH_CODES) {
      const oldestCode = processedAuthCodes.keys().next().value;
      if (!oldestCode) break;
      processedAuthCodes.delete(oldestCode);
    }

    return true;
  }, []);

  const requestPostLoginSync = useCallback((source: PostLoginSyncSource, session: Session) => {
    const now = Date.now();
    const sequence = postLoginSyncRequestSequenceRef.current + 1;
    postLoginSyncRequestSequenceRef.current = sequence;

    setPostLoginSyncRequest((current) => {
      // Keep pending login work and its result handler when subscription info arrives.
      if (source === "subscription-activated" && current?.userId === session.user.id) {
        return current;
      }
      return {
        id: `${session.user.id}:${now}:${sequence}`,
        userId: session.user.id,
        createdAt: now,
        source,
      };
    });
  }, []);

  const consumePostLoginSyncRequest = useCallback((requestId: string) => {
    setPostLoginSyncRequest((current) => (current?.id === requestId ? null : current));
  }, []);

  // The backend is the sole owner of persistent credentials and token rotation.
  const storeTokens = useCallback(
    async (next: Session | null) => {
      if (next?.refresh_token) {
        try {
          await storeSyncSession(next.refresh_token);
        } catch (cause) {
          if (backendError(cause)?.errorCode !== CONNECT_REBIND_REQUIRED) throw cause;
          const accepted = await new Promise<boolean>((resolve) => {
            rebindDecisionRef.current = resolve;
            setConfirmingRebind(true);
          });
          if (!accepted) return false;
          await storeSyncSession(next.refresh_token, true);
          // Broker links and sync state changed; discard responses from the old connection.
          await queryClient.cancelQueries();
          queryClient.removeQueries();
          setUserInfo(null);
          setPostLoginSyncRequest(null);
        }
        // Reconnect clears the backend's read-only restore flag.
        void queryClient.invalidateQueries({ queryKey: [QueryKeys.SETTINGS] });
      } else {
        await clearSyncSession();
      }
      return true;
    },
    [queryClient],
  );

  const clearLocalSession = useCallback(() => {
    setSession(null);
    setUser(null);
    setUserInfo(null);
    setPostLoginSyncRequest(null);
    setIsLoadingUserInfo(false);
    clearProcessedAuthCodes();
  }, [setSession, clearProcessedAuthCodes]);

  // The auth server no longer has the saved login (e.g. 2FA was turned on
  // elsewhere). Clear it as a sign-out does, which keeps the device's sync identity
  // and pairing, and tell the user on the sign-in screen. Callers hold the auth
  // transition.
  const expireSavedLogin = useCallback(async () => {
    clearLocalSession();
    setSessionEnded(true);
    try {
      await clearSyncSession();
    } catch {
      logger.warn("Failed to clear the ended Connect session.");
    }
    const { error: signOutError } = await supabase.auth.signOut({ scope: "local" });
    if (signOutError) logger.warn(`Local session sign out failed: ${signOutError.message}`);
  }, [clearLocalSession, supabase]);

  // A 2FA account's session is aal1 until the authenticator code is entered.
  // Pass the token: without one the SDK reads its stored session, which refreshes
  // within 90 s of expiry and would rotate the refresh token the backend owns.
  const needsMfaCode = useCallback(
    async (session: Session) => {
      const { data, error: aalError } = await supabase.auth.mfa.getAuthenticatorAssuranceLevel(
        session.access_token,
      );
      if (aalError) {
        if (isSavedLoginGone(aalError)) throw aalError;
        logger.warn(`Could not read the session's assurance level: ${aalError.message}`);
        return false;
      }
      return data.nextLevel === "aal2" && data.currentLevel !== "aal2";
    },
    [supabase],
  );

  // Store only the session the account requires: an aal1 login of a 2FA account
  // waits for the code step, so the backend never keeps it.
  const finishSignIn = useCallback(
    async (next: Session, source: PostLoginSyncSource) => {
      if (await needsMfaCode(next)) {
        setMfaChallenge({ kind: "sign-in", source });
        return false;
      }
      try {
        if (!(await storeTokens(next))) return false;
      } catch (cause) {
        // The backend checks the login with the cloud API, which asks for the code too.
        if (!isMfaRequiredError(cause)) throw cause;
        setMfaChallenge({ kind: "sign-in", source });
        return false;
      }
      setSession(next);
      setUser(next.user);
      requestPostLoginSync(source, next);
      return true;
    },
    [needsMfaCode, setMfaChallenge, storeTokens, setSession, requestPostLoginSync],
  );

  // Handle auth callback from URL (deep link or web redirect)
  const handleAuthCallback = useCallback(
    async (url: string) => {
      if (!(await ownsProfileCallback(url).catch(() => false))) return;
      const payload = parseConfiguredAuthCallbackUrl(url);

      if (!payload) {
        logger.error("Failed to parse auth callback URL - no payload");
        return;
      }

      if (payload.type === "error") {
        logger.error(`Auth callback error: ${payload.message}`);
        setError(payload.message);
        return;
      }

      if (!rememberAuthCodeIfNew(payload.code)) {
        logger.debug("Skipping duplicate auth callback code");
        return;
      }

      let didExchangeSession = false;

      try {
        await runAuthTransition(async () => {
          const { data, error: exchangeError } = await supabase.auth.exchangeCodeForSession(
            payload.code,
          );

          if (exchangeError) {
            processedAuthCodesRef.current.delete(payload.code);
            logger.error(`Failed to exchange auth code: ${exchangeError.message}`);
            setError(exchangeError.message);
            return;
          }

          if (!data.session) {
            processedAuthCodesRef.current.delete(payload.code);
            logger.error("No session returned after code exchange");
            setError(t("connect:authErrors.noSessionReturned"));
            return;
          }

          didExchangeSession = true;
          // Store tokens BEFORE setting session to avoid race condition
          if (await finishSignIn(data.session, "auth-callback")) {
            logger.info("Auth callback completed successfully");
          }
        });
      } catch (err) {
        if (!didExchangeSession) {
          processedAuthCodesRef.current.delete(payload.code);
        }
        logger.error(`Error in handleAuthCallback: ${err instanceof Error ? err.message : err}`);
        const message = err instanceof Error ? err.message : typeof err === "string" ? err : "";
        setError(message || t("connect:authErrors.completeSignInFailed"));
      }
    },
    [runAuthTransition, supabase, finishSignIn, rememberAuthCodeIfNew, t],
  );

  // Cloud restoration never gates local portfolio rendering.
  useEffect(() => {
    let cancelled = false;
    let restoring = false;
    const restoreSession = async () => {
      if (restoring || cancelled) return;
      restoring = true;
      setIsInitializing(true);
      try {
        await runAuthTransition(async () => {
          if (cancelled) return;
          const generation = sessionGenerationRef.current;
          const current = () => !cancelled && generation === sessionGenerationRef.current;
          try {
            const { accessToken, refreshToken } = await restoreSyncSession();
            if (!current()) return;
            const { data, error: setErr } = await supabase.auth.setSession({
              access_token: accessToken,
              refresh_token: refreshToken,
            });
            // For a deleted login the SDK emits SIGNED_OUT before returning, which
            // ends current(). Logins run in this same transition, so none is newer.
            if (setErr && isSavedLoginGone(setErr) && !cancelled) {
              await expireSavedLogin();
              return;
            }
            if (!current()) return;
            if (setErr || !data.session) throw setErr ?? new Error("No restored session");
            let needsCode: boolean;
            try {
              needsCode = await needsMfaCode(data.session);
            } catch (cause) {
              // As above: the SDK has already signed out the deleted login.
              if (!isSavedLoginGone(cause) || cancelled) throw cause;
              await expireSavedLogin();
              return;
            }
            if (needsCode) {
              // Keep the saved login; the code step steps it up instead of signing out.
              if (!current()) return;
              setIsSessionUnavailable(false);
              setMfaChallenge({ kind: "restore" });
              return;
            }
            if (!current()) return;
            setSession(data.session);
            setUser(data.session.user);
          } catch (cause) {
            if (!current()) return;
            if (backendError(cause)?.errorCode === CONNECT_REBIND_REQUIRED) {
              // Explicit login presents the account-change confirmation; retain saved credentials.
              setIsSessionUnavailable(false);
              return;
            }
            if (isSavedLoginGone(cause)) {
              // E.g. 2FA was turned on elsewhere. Signing in again asks for the code.
              await expireSavedLogin();
              return;
            }
            // Only authoritative absence/invalidated credentials means signed out.
            const configured = await getSyncSessionStatus()
              .then((s) => s.isConfigured)
              .catch(() => true);
            if (current()) setIsSessionUnavailable(configured);
          }
        });
      } finally {
        restoring = false;
        if (!cancelled) setIsInitializing(false);
      }
    };
    restoreRef.current = restoreSession;
    void restoreSession();

    // Listen for auth state changes
    const {
      data: { subscription },
    } = supabase.auth.onAuthStateChange((event) => {
      if (cancelled) return;
      // Explicit auth operations install sessions after backend persistence. A
      // local SDK sign-out must never delete a newer backend session.
      if (event === "SIGNED_OUT") {
        setSession(null);
        setUser(null);
        setUserInfo(null);
        setIsLoadingUserInfo(false);
        setPostLoginSyncRequest(null);
        clearProcessedAuthCodes();
      }
    });

    return () => {
      cancelled = true;
      subscription.unsubscribe();
    };
  }, [
    supabase,
    runAuthTransition,
    setSession,
    needsMfaCode,
    setMfaChallenge,
    expireSavedLogin,
    clearProcessedAuthCodes,
    isAuthenticated,
  ]);

  useEffect(() => {
    if (!isSessionUnavailable) return;
    const retry = () => {
      void retrySession();
    };
    window.addEventListener("online", retry);
    window.addEventListener("focus", retry);
    return () => {
      window.removeEventListener("online", retry);
      window.removeEventListener("focus", retry);
    };
  }, [isSessionUnavailable, retrySession]);

  // Listen for deep link events on desktop
  useEffect(() => {
    if (!isTauri) return;

    let unlistenFn: (() => Promise<void>) | undefined;
    let cancelled = false;

    const setupDeepLinkListener = async () => {
      try {
        unlistenFn = await listenDeepLink<string>((event) => {
          if (cancelled) return;
          const url = event.payload;

          const authPayload = parseConfiguredAuthCallbackUrl(url);
          if (authPayload) {
            void handleAuthCallback(url);
          }
        });
      } catch (_err) {
        logger.error("Failed to set up deep link listener.");
      }

      try {
        const currentUrls = await getCurrentDeepLinks();
        if (cancelled) return;

        for (const url of currentUrls) {
          if (parseConfiguredAuthCallbackUrl(url)) {
            void handleAuthCallback(url);
          }
        }
      } catch (_err) {
        logger.error("Failed to read startup deep links.");
      }
    };

    void setupDeepLinkListener();

    return () => {
      cancelled = true;
      void unlistenFn?.();
    };
  }, [handleAuthCallback]);

  useEffect(() => {
    void profileCommand<string | null>("profile_auth_storage", { operation: "callback" }, true)
      .then((url) => {
        if (url) return handleAuthCallback(url);
      })
      .catch(() => undefined);
  }, [handleAuthCallback]);

  // Handle auth callback on mount (webview redirect callback)
  // This works for both web and desktop (when OAuth happens in webview)
  useEffect(() => {
    const currentUrl = window.location.href;
    if (parseConfiguredAuthCallbackUrl(currentUrl)) {
      void handleAuthCallback(currentUrl);
      // Clean up URL after handling
      window.history.replaceState({}, document.title, window.location.pathname);
    }
  }, [handleAuthCallback]);

  const signInWithEmail = useCallback(
    async (email: string, password: string) => {
      setIsLoading(true);
      setError(null);

      try {
        await runAuthTransition(async () => {
          const { data, error: signInError } = await supabase.auth.signInWithPassword({
            email,
            password,
          });

          if (signInError) {
            throw signInError;
          }

          if (data.session) {
            // Store tokens BEFORE setting session to avoid race condition
            await finishSignIn(data.session, "email-sign-in");
          }
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : t("connect:authErrors.signInFailed");
        setError(message);
        throw err;
      } finally {
        setIsLoading(false);
      }
    },
    [runAuthTransition, supabase, finishSignIn, t],
  );

  const signUpWithEmail = useCallback(
    async (email: string, password: string) => {
      setIsLoading(true);
      setError(null);

      try {
        await runAuthTransition(async () => {
          const { data, error: signUpError } = await supabase.auth.signUp({
            email,
            password,
            options: {
              emailRedirectTo: beginProfileLogin(
                isTauri ? DESKTOP_DEEP_LINK_URL : getWebRedirectUrl(),
              ),
            },
          });

          if (signUpError) {
            throw signUpError;
          }

          // If email confirmation is not required, user will be signed in
          if (data.session) {
            // Store tokens BEFORE setting session to avoid race condition
            await finishSignIn(data.session, "email-sign-up");
          } else if (data.user && !data.session) {
            // Email confirmation required
            setError(t("connect:authErrors.confirmEmail"));
          }
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : t("connect:authErrors.signUpFailed");
        setError(message);
        throw err;
      } finally {
        setIsLoading(false);
      }
    },
    [runAuthTransition, supabase, finishSignIn, t],
  );

  const signInWithOAuth = useCallback(
    async (provider: "google" | "apple" | "github") => {
      setIsLoading(true);
      setError(null);

      try {
        const platform = isTauri ? await getPlatform() : null;
        const isMobile = platform?.is_mobile ?? false;

        // Mobile: use native web auth with a deep link callback because Google blocks OAuth
        // from embedded webviews.
        const useNativeMobileWebAuth = isTauri && isMobile;

        // Determine redirect URL based on platform
        // Native mobile web auth always needs a deep link URL (works in dev and prod)
        // Desktop prod uses hosted callback → deep link (can't use in dev - URL scheme not registered)
        // Dev mode uses webview redirect (simpler, no deep link registration needed)
        const redirectUrl = useNativeMobileWebAuth
          ? DESKTOP_DEEP_LINK_URL // Mobile: direct custom scheme, captured by native web auth
          : isTauri && import.meta.env.PROD
            ? HOSTED_OAUTH_CALLBACK_URL // Hosted bounce preserves the profile flow fragment
            : getWebRedirectUrl(); // Web or dev mode

        const useSystemBrowser = isTauri && import.meta.env.PROD && !useNativeMobileWebAuth;
        const queryParams =
          provider === "google"
            ? {
                // Forces the account chooser instead of silently reusing the last Google session.
                prompt: "select_account",
              }
            : undefined;

        const { data, error: oauthError } = await supabase.auth.signInWithOAuth({
          provider,
          options: {
            skipBrowserRedirect: useSystemBrowser || useNativeMobileWebAuth,
            redirectTo: beginProfileLogin(redirectUrl),
            queryParams,
          },
        });

        if (oauthError) {
          throw oauthError;
        }

        // Mobile: use the native web-auth plugin instead of the embedded webview.
        if (useNativeMobileWebAuth && data.url) {
          try {
            await launchProfileOAuth(data.url);
          } catch (authErr) {
            // User cancelled or auth failed
            const message =
              authErr instanceof Error ? authErr.message : "Authentication was cancelled";
            logger.error(`Native web auth error: ${message}`);
            // Don't throw if user just cancelled
            if (!message.toLowerCase().includes("cancel")) {
              throw authErr;
            }
            logger.info("OAuth authentication was cancelled by user");
          }
          return;
        }

        // Desktop: Open the OAuth URL in the system browser
        if (useSystemBrowser && data.url) {
          await openUrlInBrowser(data.url);
        }
      } catch (err) {
        const message = err instanceof Error ? err.message : t("connect:authErrors.oauthFailed");
        setError(message);
        throw err;
      } finally {
        setIsLoading(false);
      }
    },
    [supabase, handleAuthCallback, t],
  );

  const signInWithMagicLink = useCallback(
    async (email: string) => {
      setIsLoading(true);
      setError(null);

      try {
        const platform = isTauri ? await getPlatform() : null;
        const isMobile = platform?.is_mobile ?? false;

        const redirectUrl =
          isTauri && import.meta.env.PROD
            ? isMobile
              ? HOSTED_OAUTH_CALLBACK_URL // Hosted bounce preserves the profile flow fragment
              : DESKTOP_DEEP_LINK_URL // Desktop: direct wealthfolio:// from email client
            : getWebRedirectUrl();

        const { error: otpError } = await supabase.auth.signInWithOtp({
          email,
          options: {
            // Redirect URL for when user clicks the magic link
            emailRedirectTo: beginProfileLogin(redirectUrl),
          },
        });

        if (otpError) {
          throw otpError;
        }

        // Don't throw error - magic link sent successfully
        // The UI will handle showing success message
      } catch (err) {
        const message =
          err instanceof Error ? err.message : t("connect:authErrors.magicLinkFailed");
        setError(message);
        throw err;
      } finally {
        setIsLoading(false);
      }
    },
    [supabase, t],
  );

  const verifyOtp = useCallback(
    async (email: string, token: string) => {
      setIsLoading(true);
      setError(null);

      try {
        await runAuthTransition(async () => {
          const { data, error: verifyError } = await supabase.auth.verifyOtp({
            email,
            token,
            type: "email",
          });

          if (verifyError) {
            throw verifyError;
          }

          if (data.session) {
            // Store tokens BEFORE setting session to avoid race condition
            await finishSignIn(data.session, "otp");
          }
        });
      } catch (err) {
        const message =
          err instanceof Error ? err.message : t("connect:authErrors.invalidVerificationCode");
        setError(message);
        throw err;
      } finally {
        setIsLoading(false);
      }
    },
    [runAuthTransition, supabase, finishSignIn, t],
  );

  const signOut = useCallback(async () => {
    await runAuthTransition(async () => {
      setIsLoading(true);
      setError(null);
      clearLocalSession();
      setSessionEnded(false);
      try {
        // Cleanup is local and independent of the remote auth service's availability.
        await clearSyncSession();
        const { error: signOutError } = await supabase.auth.signOut({ scope: "local" });
        if (signOutError) logger.warn(`Server-side sign out failed: ${signOutError.message}`);
      } catch (err) {
        setError(err instanceof Error ? err.message : t("connect:authErrors.signOutFailed"));
        throw err;
      } finally {
        setIsLoading(false);
      }
    });
  }, [runAuthTransition, clearLocalSession, supabase, t]);

  // Runs in verifyMfaCode's transition. Returns the verified session, or null
  // when the saved login turned out to be deleted (now signed out).
  // A new sign-in's code step. The SDK owns this login until it is stored, so
  // its own refreshes don't touch the backend's token.
  const verifySignInCode = useCallback(
    async (code: string): Promise<Session> => {
      const { data: factors, error: factorsError } = await supabase.auth.mfa.listFactors();
      if (factorsError) throw factorsError;
      // The code may come from any of the user's authenticators (e.g. a backup app),
      // as on the dashboard: try each until one accepts it. Without a verified
      // authenticator (2FA turned off meanwhile) the login needs no code.
      let verifyError: AuthError | null = null;
      for (const factor of factors.totp) {
        ({ error: verifyError } = await supabase.auth.mfa.challengeAndVerify({
          factorId: factor.id,
          code,
        }));
        if (!verifyError || !isMfaCodeRejected(verifyError)) break;
      }
      if (verifyError) throw verifyError;
      const {
        data: { session: next },
        error: sessionError,
      } = await supabase.auth.getSession();
      if (sessionError) throw sessionError;
      if (!next) throw new Error(t("connect:authErrors.noSessionReturned"));
      return next;
    },
    [supabase, t],
  );

  // The saved login's code step runs in the backend with its own token, so the
  // backend keeps the rotated login and the app never holds a newer one. Returns
  // the stepped-up session, or null when the login turned out to be deleted.
  const verifySavedLoginCode = useCallback(
    async (code: string): Promise<Session | null> => {
      try {
        await verifySyncSessionMfa(code);
        const { accessToken, refreshToken } = await restoreSyncSession();
        const { data, error: setErr } = await supabase.auth.setSession({
          access_token: accessToken,
          refresh_token: refreshToken,
        });
        if (setErr) throw setErr;
        if (!data.session) throw new Error(t("connect:authErrors.noSessionReturned"));
        return data.session;
      } catch (cause) {
        // E.g. 2FA was turned on elsewhere, which deletes the login; the sign-in
        // screen then asks for a code.
        if (!isSavedLoginGone(cause)) throw cause;
        await expireSavedLogin();
        return null;
      }
    },
    [supabase, expireSavedLogin, t],
  );

  const verifyMfaCode = useCallback(
    async (code: string) => {
      await runAuthTransition(async () => {
        const challenge = mfaChallengeRef.current;
        if (challenge?.kind === "sign-in") {
          // After a failed handoff, retry it rather than asking for another code.
          const next = verifiedPendingRef.current ?? (await verifySignInCode(code));
          verifiedPendingRef.current = next;
          if (!(await storeTokens(next))) {
            setMfaChallenge(null);
            return;
          }
          setSession(next);
          setUser(next.user);
          requestPostLoginSync(challenge.source, next);
          return;
        }
        if (!challenge && !sessionRef.current) return;
        const next = await verifySavedLoginCode(code);
        if (!next) return;
        setSession(next);
        setUser(next.user);
        requestPostLoginSync("mfa", next);
      });
    },
    [
      runAuthTransition,
      verifySignInCode,
      verifySavedLoginCode,
      storeTokens,
      setMfaChallenge,
      setSession,
      requestPostLoginSync,
    ],
  );

  const cancelMfaChallenge = useCallback(async () => {
    if (mfaChallengeRef.current?.kind !== "sign-in") return signOut();
    await runAuthTransition(async () => {
      setMfaChallenge(null);
      // Nothing was stored for this login; end it on the auth server only.
      const { error: signOutError } = await supabase.auth.signOut({ scope: "local" });
      if (signOutError) logger.warn(`Sign out failed: ${signOutError.message}`);
    });
  }, [runAuthTransition, setMfaChallenge, signOut, supabase]);

  // MFA_REQUIRED means one of two things. If 2FA was turned on elsewhere, Supabase
  // deleted this login and only signing in again helps. If the login still exists
  // at aal1, entering a code resumes sync. Check which before offering the code.
  // Checks of the saved login run in the auth transition: when a token's session
  // is gone, the SDK drops whatever session it holds, so no login may land meanwhile.
  const reportMfaRequired = useCallback(() => {
    if (!sessionRef.current || isMfaRequiredRef.current || mfaProbeRef.current) return;
    mfaProbeRef.current = true;
    const loginGeneration = loginGenerationRef.current;
    void runAuthTransition(async () => {
      // The report was about a login that has since been replaced or signed out.
      if (loginGeneration !== loginGenerationRef.current || !sessionRef.current) return;
      try {
        const { accessToken } = await restoreSyncSession();
        const { error: userError } = await supabase.auth.getUser(accessToken);
        if (userError) throw userError;
        setIsMfaRequired(true);
      } catch (cause) {
        if (isSavedLoginGone(cause)) await expireSavedLogin();
        // Otherwise offer the code step; it checks the login again.
        else setIsMfaRequired(true);
      }
    }).finally(() => {
      mfaProbeRef.current = false;
    });
  }, [runAuthTransition, supabase, setIsMfaRequired, expireSavedLogin]);

  // Read factors with an access token the backend minted: the SDK's stored
  // session could refresh with a refresh token the backend already rotated.
  const fetchMfaEnabled = useCallback(
    () =>
      runAuthTransition(async () => {
        try {
          const { accessToken } = await restoreSyncSession();
          const { data, error: userError } = await supabase.auth.getUser(accessToken);
          if (userError) throw userError;
          return hasVerifiedTotpFactor(data.user);
        } catch (cause) {
          if (isSavedLoginGone(cause)) await expireSavedLogin();
          throw cause;
        }
      }),
    [runAuthTransition, supabase, expireSavedLogin],
  );

  // Only a missing backend auth session signs the user out; subscription access is separate.
  const reconcileSession = useCallback(async () => {
    const generation = sessionGenerationRef.current;
    if (!sessionRef.current) return;
    await runAuthTransition(async () => {
      if (generation !== sessionGenerationRef.current) return;
      const status = await getSyncSessionStatus();
      if (generation !== sessionGenerationRef.current || status.isConfigured) return;
      // The backend dropped the login without a sign-out here, e.g. its refresh was rejected.
      clearLocalSession();
      setSessionEnded(true);
      const { error: signOutError } = await supabase.auth.signOut({ scope: "local" });
      if (signOutError) logger.warn(`Local session sign out failed: ${signOutError.message}`);
    });
  }, [runAuthTransition, clearLocalSession, supabase]);

  const clearError = useCallback(() => setError(null), []);

  // Fetch user info from the cloud API
  const refetchUserInfo = useCallback(() => {
    const generation = sessionGenerationRef.current;
    const pending = userInfoInFlightRef.current;
    if (pending?.generation === generation) return pending.promise;
    const promise = (async () => {
      const request = ++userInfoRequestRef.current;
      const isCurrent = () =>
        generation === sessionGenerationRef.current && request === userInfoRequestRef.current;
      if (!sessionRef.current) return;
      setIsLoadingUserInfo(true);
      let requestedUserInfo = false;
      try {
        await reconcileSession();
        if (!isCurrent()) return;
        // Still reconcile local sign-out while suppressing cloud retries during a rate limit.
        if (performance.now() < userInfoRetryAtRef.current) {
          setError(userInfoRateLimitMessageRef.current);
          return;
        }
        userInfoRetryAtRef.current = 0;
        userInfoRateLimitMessageRef.current = null;
        setUserInfoRetryAt(0);
        setError(null);
        requestedUserInfo = true;
        const info = await getUserInfo();
        if (!isCurrent()) return;
        userInfoRetryAtRef.current = 0;
        const access = hasBrokerSync(info)
          ? "broker"
          : isSubscriptionStatusActive(info.team?.subscription_status)
            ? "device"
            : "none";
        if (syncAccessRef.current !== access && access !== "none" && sessionRef.current) {
          requestPostLoginSync("subscription-activated", sessionRef.current);
        }
        syncAccessRef.current = access;
        setUserInfo(info);
      } catch (err) {
        if (!isCurrent()) return;
        if (requestedUserInfo && isMfaRequiredError(err)) {
          // Keep the account on screen while checking whether a code can resume sync.
          reportMfaRequired();
          return;
        }
        if (requestedUserInfo && isSavedLoginGone(err)) {
          // The backend's refresh was rejected and it cleared the login.
          void reconcileSession();
          return;
        }
        logger.error("Failed to fetch user info from API.");
        const message = err instanceof Error ? err.message : typeof err === "string" ? err : "";
        const rateLimited =
          requestedUserInfo &&
          (backendError(err)?.errorCode === "RATE_LIMITED" ||
            /\bAPI error (\d{3})\b/.exec(message)?.[1] === "429");
        if (rateLimited) {
          const retryAt = performance.now() + USER_INFO_RATE_LIMIT_BACKOFF_MS;
          userInfoRetryAtRef.current = retryAt;
          userInfoRateLimitMessageRef.current = message;
          setUserInfoRetryAt(retryAt);
        } else if (requestedUserInfo || performance.now() >= userInfoRetryAtRef.current) {
          userInfoRetryAtRef.current = 0;
          userInfoRateLimitMessageRef.current = null;
          setUserInfoRetryAt(0);
          setUserInfo(null);
        }
        setError(
          err instanceof Error || rateLimited
            ? message
            : t("connect:authErrors.fetchUserInfoFailed"),
        );
      } finally {
        if (isCurrent()) setIsLoadingUserInfo(false);
      }
    })();
    const active = { generation, promise };
    userInfoInFlightRef.current = active;
    const clear = () => {
      if (userInfoInFlightRef.current === active) userInfoInFlightRef.current = null;
    };
    void promise.then(clear, clear);
    return promise;
  }, [reconcileSession, reportMfaRequired, requestPostLoginSync, t]);

  // The regular poll can run just before the cooldown expires. Retry at its own deadline.
  useEffect(() => {
    if (!userInfoRetryAt) return;
    let timeout: number;
    const retryWhenReady = () => {
      const remaining = userInfoRetryAtRef.current - performance.now();
      if (remaining > 0) {
        timeout = window.setTimeout(retryWhenReady, Math.ceil(remaining));
      } else if (userInfoRetryAtRef.current) {
        void refetchUserInfo();
      }
    };
    timeout = window.setTimeout(
      retryWhenReady,
      Math.ceil(Math.max(0, userInfoRetryAt - performance.now())),
    );
    return () => window.clearTimeout(timeout);
  }, [userInfoRetryAt, refetchUserInfo]);

  useEffect(() => {
    if (session) void refetchUserInfo();
    else setUserInfo(null);
    return () => {
      userInfoRequestRef.current += 1;
      userInfoInFlightRef.current = null;
    };
  }, [session, refetchUserInfo]);

  useEffect(() => {
    if (!session) return;
    const handleFocus = () => {
      if (document.visibilityState === "visible") void refetchUserInfo();
    };
    const handleVisibility = () => {
      if (document.visibilityState === "visible") void refetchUserInfo();
    };
    const interval = window.setInterval(handleFocus, 60_000);
    window.addEventListener("focus", handleFocus);
    document.addEventListener("visibilitychange", handleVisibility);
    return () => {
      window.clearInterval(interval);
      window.removeEventListener("focus", handleFocus);
      document.removeEventListener("visibilitychange", handleVisibility);
    };
  }, [session, refetchUserInfo]);

  // Extract team_id from user's app_metadata
  const teamId = useMemo(() => {
    return (user?.app_metadata?.team_id as string | undefined) ?? null;
  }, [user]);

  const value = useMemo<WealthfolioConnectContextValue>(
    () => ({
      isEnabled: true,
      isConnected: !!session,
      isInitializing,
      isSessionUnavailable,
      retrySession,
      isLoading,
      isLoadingUserInfo,
      isUserInfoRateLimited: userInfoRetryAt > 0,
      user,
      session,
      teamId,
      userInfo,
      postLoginSyncRequest,
      error: error ? profileAwareErrorMessage(error, t) : error,
      mfaChallenge: mfaChallenge?.kind ?? null,
      isMfaRequired,
      sessionEnded,
      signInWithEmail,
      signUpWithEmail,
      signInWithOAuth,
      signInWithMagicLink,
      verifyOtp,
      signOut,
      clearError,
      refetchUserInfo,
      consumePostLoginSyncRequest,
      verifyMfaCode,
      cancelMfaChallenge,
      reportMfaRequired,
      fetchMfaEnabled,
    }),
    [
      session,
      isInitializing,
      isSessionUnavailable,
      retrySession,
      isLoading,
      isLoadingUserInfo,
      userInfoRetryAt,
      user,
      teamId,
      userInfo,
      postLoginSyncRequest,
      error,
      mfaChallenge,
      isMfaRequired,
      sessionEnded,
      signInWithEmail,
      signUpWithEmail,
      signInWithOAuth,
      signInWithMagicLink,
      verifyOtp,
      signOut,
      clearError,
      refetchUserInfo,
      consumePostLoginSyncRequest,
      verifyMfaCode,
      cancelMfaChallenge,
      reportMfaRequired,
      fetchMfaEnabled,
      t,
    ],
  );

  return (
    <WealthfolioConnectContext.Provider value={value}>
      {children}
      <Dialog
        open={confirmingRebind}
        onOpenChange={(open) => {
          if (!open) decideRebind(false);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("connect:rebind.title")}</DialogTitle>
            <DialogDescription>{t("connect:rebind.description")}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => decideRebind(false)}>
              {t("connect:rebind.cancel")}
            </Button>
            <Button onClick={() => decideRebind(true)}>{t("connect:rebind.confirm")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </WealthfolioConnectContext.Provider>
  );
}

// Main provider that chooses enabled/disabled path based on configuration
export function WealthfolioConnectProvider({ children }: { children: ReactNode }) {
  const [isCapabilityCheckComplete, setIsCapabilityCheckComplete] = useState(!CONNECT_ENABLED);
  const [isCloudSyncAvailable, setIsCloudSyncAvailable] = useState(false);

  useEffect(() => {
    if (!CONNECT_ENABLED) return;

    let cancelled = false;

    void getPlatform()
      .then((platform) => {
        if (cancelled) return;
        setIsCloudSyncAvailable(
          platform.capabilities?.cloud_sync ?? platform.capabilities?.connect_sync ?? true,
        );
      })
      .catch(() => {
        // Fall back to enabled on detection errors to preserve current behavior.
        if (cancelled) return;
        setIsCloudSyncAvailable(true);
      })
      .finally(() => {
        if (cancelled) return;
        setIsCapabilityCheckComplete(true);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  if (!isCapabilityCheckComplete) return <StartupScreen />;

  if (!CONNECT_ENABLED || !isCloudSyncAvailable) {
    return (
      <WealthfolioConnectContext.Provider value={disabledContextValue}>
        {children}
      </WealthfolioConnectContext.Provider>
    );
  }

  return <EnabledWealthfolioConnectProvider>{children}</EnabledWealthfolioConnectProvider>;
}

export const useWealthfolioConnect = () => {
  const ctx = useContext(WealthfolioConnectContext);
  if (!ctx) {
    throw new Error("useWealthfolioConnect must be used within a WealthfolioConnectProvider");
  }
  return ctx;
};

export const useOptionalWealthfolioConnect = () =>
  useContext(WealthfolioConnectContext) ?? disabledContextValue;
