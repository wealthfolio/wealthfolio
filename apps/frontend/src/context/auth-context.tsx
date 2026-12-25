import { revokeProfileSession, hasProfileSession } from "@/features/profiles/session";
import {
  TOKEN_SESSION_REQUEST_HEADER,
  clearRemoteSessionToken,
  getRemoteSessionToken,
  remoteSessionGeneration,
  remoteSessionTokenState,
  setRemoteSessionToken,
} from "@/features/remote-mode/remote-session-token";
import { cancelRemoteOidc } from "@/features/remote-mode/oidc-return";
import { RemoteModeChangeServer } from "@/features/remote-mode/remote-mode-change-server";
import { useRemoteMode } from "@/features/remote-mode/remote-mode-context";
import { isTauriShell } from "@/features/remote-mode/remote-mode-config";
import { fetchCredentials, getRemoteBaseUrl, resolveApiUrl } from "../adapters/web/remote-base-url";
import { isWeb } from "@/adapters";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { reloadApplication } from "@/lib/reload-application";
import { setUnauthorizedHandler, type AuthFailure } from "@/lib/auth-token";
import { useQueryClient } from "@tanstack/react-query";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";

interface AuthContextValue {
  requiresAuth: boolean;
  requiresPassword: boolean;
  oidcEnabled: boolean;
  isAuthenticated: boolean;
  statusLoading: boolean;
  statusError: boolean;
  loginLoading: boolean;
  loginError: string | null;
  login: (password: string) => Promise<void>;
  logout: () => void;
  clearError: () => void;
}

/** Translation keys for `?oidc_error=` codes set by the server callback. */
const OIDC_ERROR_KEYS: Record<string, string> = {
  oidc_forbidden: "auth:context.oidcErrors.forbidden",
  oidc_provider_error: "auth:context.oidcErrors.providerError",
  oidc_expired: "auth:context.oidcErrors.expired",
  oidc_state_mismatch: "auth:context.oidcErrors.stateMismatch",
  oidc_exchange_failed: "auth:context.oidcErrors.exchangeFailed",
  oidc_invalid_token: "auth:context.oidcErrors.invalidToken",
  oidc_no_id_token: "auth:context.oidcErrors.noIdToken",
  oidc_missing_params: "auth:context.oidcErrors.missingParams",
  oidc_not_configured: "auth:context.oidcErrors.notConfigured",
  oidc_internal: "auth:context.oidcErrors.internal",
};

/** Resolve a server OIDC error code to a localized message. */
function resolveOidcError(t: TFunction, code: string): string {
  const key = OIDC_ERROR_KEYS[code];
  return key ? t(key) : t("auth:context.oidcErrors.generic");
}

/**
 * One-shot per-tab guard for the automatic SSO redirect. Armed before every
 * automatic redirect and on logout; cleared only once `/auth/me` confirms a
 * session. While armed, the login page suppresses further automatic redirects
 * (the manual SSO button is unaffected), so a callback that fails to establish
 * a session — no cookie, `/auth/me` rejecting — lands on the login page once
 * instead of looping through the IdP.
 */
export const SSO_REDIRECT_GUARD_STORAGE_KEY = "wf.sso-redirect-guard";

function clearSsoRedirectGuard() {
  try {
    window.sessionStorage.removeItem(SSO_REDIRECT_GUARD_STORAGE_KEY);
  } catch {
    // noop – sessionStorage may be unavailable
  }
}

const AuthContext = createContext<AuthContextValue | undefined>(undefined);

export function AuthProvider({ children }: { children: React.ReactNode }) {
  const { t } = useTranslation();
  const queries = useQueryClient();
  const invalidateSession = useCallback(() => {
    // AuthGate can unmount ProfileShell. Revoke and clear here even without its listener.
    // A first-time sign-in has no profile grant to revoke.
    if (hasProfileSession()) revokeProfileSession();
    // A dead Bearer token must not be re-sent on the next launch.
    void clearRemoteSessionToken().catch(() => undefined);
    void queries.cancelQueries();
    queries.clear();
  }, [queries]);
  const [requiresPassword, setRequiresPassword] = useState(false);
  const [oidcEnabled, setOidcEnabled] = useState(false);
  const [statusLoading, setStatusLoading] = useState(isWeb);
  const [statusError, setStatusError] = useState(false);
  const [cookieSession, setCookieSession] = useState(false);
  const [loginLoading, setLoginLoading] = useState(false);
  const [loginError, setLoginError] = useState<string | null>(null);
  const cookieSessionRef = useRef(false);

  // Sync this ref and the unauthorized handler below in layout effects, so both match the commit
  // that rendered the content even when a 401 is reported before passive effects run.
  useLayoutEffect(() => {
    cookieSessionRef.current = cookieSession;
  }, [cookieSession]);

  useEffect(() => {
    if (!isWeb) {
      setStatusLoading(false);
      return;
    }
    let cancelled = false;
    const loadStatus = async () => {
      try {
        const response = await fetch(resolveApiUrl("/api/v1/auth/status"), {
          credentials: fetchCredentials(),
        });
        if (cancelled) return;
        if (response.status === 401) invalidateSession();
        if (!response.ok) throw new Error("Authentication status check failed");
        const data: unknown = await response.json();
        if (
          !data ||
          typeof data !== "object" ||
          !("requiresPassword" in data) ||
          typeof data.requiresPassword !== "boolean" ||
          !("oidcEnabled" in data) ||
          typeof data.oidcEnabled !== "boolean"
        ) {
          throw new Error("Invalid authentication status");
        }
        if (cancelled) return;
        if (getRemoteBaseUrl() && !data.requiresPassword && !data.oidcEnabled) {
          throw new Error("Remote Mode requires server authentication.");
        }
        setRequiresPassword(data.requiresPassword);
        setOidcEnabled(data.oidcEnabled);

        if (data.requiresPassword || data.oidcEnabled) {
          // In the Tauri shell the session is a Bearer token, not a cookie:
          // attach it so a restart restores the session without a login.
          const sessionToken = await getRemoteSessionToken();
          const meRes = await fetch(resolveApiUrl("/api/v1/auth/me"), {
            credentials: fetchCredentials(),
            headers: sessionToken ? { Authorization: `Bearer ${sessionToken}` } : {},
          });
          if (cancelled) return;
          if (meRes.status === 401) {
            // A 401 only proves the session is dead when the probe carried
            // the session's credential. In the shell the token read can fail
            // transiently (keychain hiccup, superseded load) and the probe
            // goes out bare; wiping the stored token on that 401 logs a
            // valid session out (seen live: probe 401 → re-login 4s later).
            // Treat an inconclusive probe as a failed check — Retry re-runs
            // it — and only invalidate when the probe carried a token or no
            // token is stored. Browsers have no token by design and keep
            // the old behaviour.
            if (
              !sessionToken &&
              isTauriShell() &&
              getRemoteBaseUrl() &&
              remoteSessionTokenState() === "unknown"
            ) {
              throw new Error("Authentication session check failed");
            }
            invalidateSession();
            setCookieSession(false);
            return;
          }
          if (!meRes.ok) throw new Error("Authentication session check failed");
          const session: unknown = await meRes.json();
          if (
            !session ||
            typeof session !== "object" ||
            !("authenticated" in session) ||
            session.authenticated !== true
          ) {
            throw new Error("Invalid authentication session");
          }
          if (!cancelled) {
            clearSsoRedirectGuard();
            setCookieSession(true);
          }
        }
      } catch {
        if (!cancelled) setStatusError(true);
      } finally {
        if (!cancelled) setStatusLoading(false);
      }
    };

    void loadStatus();
    return () => {
      cancelled = true;
    };
  }, [invalidateSession]);

  useLayoutEffect(() => {
    const handler = (reason: AuthFailure) => {
      if (reason === "expired") invalidateSession();
      const hadSession = cookieSessionRef.current;
      setCookieSession(false);
      if (reason === "signIn" || (!requiresPassword && !oidcEnabled)) {
        setStatusError(true);
      }
      if (hadSession && reason === "expired") {
        setLoginError(t("auth:context.sessionExpired"));
      }
    };
    setUnauthorizedHandler(handler);
    return () => {
      setUnauthorizedHandler(null);
    };
  }, [requiresPassword, oidcEnabled, t, invalidateSession]);

  // Surface OIDC callback errors passed back as `?oidc_error=<code>`.
  useEffect(() => {
    if (!isWeb) return;
    const params = new URLSearchParams(window.location.search);
    const code = params.get("oidc_error");
    if (!code) return;
    setLoginError(resolveOidcError(t, code));
    params.delete("oidc_error");
    const query = params.toString();
    const newUrl = window.location.pathname + (query ? `?${query}` : "") + window.location.hash;
    window.history.replaceState({}, "", newUrl);
  }, [t]);

  const login = useCallback(
    async (password: string) => {
      cancelRemoteOidc();
      const origin = getRemoteBaseUrl();
      const generation = remoteSessionGeneration();
      setLoginLoading(true);
      setLoginError(null);
      try {
        // In the Tauri shell the cookie does not survive WebKit: ask the
        // server for the session token in the body as well.
        const loginHeaders: Record<string, string> = {
          "Content-Type": "application/json",
        };
        if (isTauriShell()) loginHeaders[TOKEN_SESSION_REQUEST_HEADER] = "1";
        const response = await fetch(resolveApiUrl("/api/v1/auth/login"), {
          method: "POST",
          headers: loginHeaders,
          body: JSON.stringify({ password }),
          credentials: fetchCredentials(),
          ...(origin ? { redirect: "error" } : {}),
        });
        if (!response.ok) {
          if (response.status === 404) {
            setRequiresPassword(false);
          }
          let message = t("auth:context.invalidPassword");
          try {
            const body = (await response.json()) as { message?: string } | null;
            if (body?.message === "Invalid password" || body?.message === "Unauthorized") {
              message = t("auth:context.invalidPassword");
            } else if (body?.message === "Authentication is not configured for this server") {
              message = t("auth:context.notConfigured");
            } else {
              message = body?.message ?? message;
            }
          } catch (parseError) {
            console.error("Failed to parse login error", parseError);
          }
          throw new Error(message);
        }
        // Cookie is set by the server via Set-Cookie header; the Tauri shell
        // also receives the Bearer token in the body and keeps it in the
        // secure store (the cookie does not survive WebKit).
        const loginBody: unknown = await response
          .clone()
          .json()
          .catch(() => null);
        if (
          loginBody &&
          typeof loginBody === "object" &&
          "token" in loginBody &&
          typeof loginBody.token === "string" &&
          loginBody.token
        ) {
          if (origin !== getRemoteBaseUrl() || generation !== remoteSessionGeneration()) return;
          await setRemoteSessionToken(loginBody.token, { origin, generation });
          if (origin !== getRemoteBaseUrl() || (origin && !(await getRemoteSessionToken()))) return;
        } else if (origin) {
          throw new Error(t("auth:context.loginFailed"));
        }
        setCookieSession(true);
        setLoginError(null);
      } catch (error) {
        const message = error instanceof Error ? error.message : t("auth:context.loginFailed");
        setCookieSession(false);
        setLoginError(message);
        throw error;
      } finally {
        setLoginLoading(false);
      }
    },
    [t],
  );

  const logout = useCallback(() => {
    cancelRemoteOidc();
    if (getRemoteBaseUrl()) {
      // Capture the Bearer session before clearing it so the server can revoke
      // the profile grant associated with this login.
      const url = resolveApiUrl("/api/v1/auth/logout");
      void getRemoteSessionToken().then((token) => {
        invalidateSession();
        if (token) {
          void fetch(url, {
            method: "POST",
            credentials: "omit",
            headers: { Authorization: `Bearer ${token}` },
            redirect: "error",
          }).catch(() => undefined);
        }
      });
      setCookieSession(false);
      setLoginError(null);
      return;
    }
    invalidateSession();
    if (isWeb) {
      try {
        window.sessionStorage.setItem(SSO_REDIRECT_GUARD_STORAGE_KEY, "1");
      } catch {
        // noop – sessionStorage may be unavailable
      }
      if (oidcEnabled) {
        // Full-page navigation: the server clears the session (and OIDC id-token
        // cookie) and may redirect to the IdP for single logout.
        window.location.href = resolveApiUrl("/api/v1/auth/oidc/logout");
        return;
      }
      // Clear server-side cookie session
      fetch(resolveApiUrl("/api/v1/auth/logout"), {
        method: "POST",
        credentials: fetchCredentials(),
      }).catch(() => {});
    }
    setCookieSession(false);
    setLoginError(null);
  }, [oidcEnabled, invalidateSession]);

  const clearError = useCallback(() => setLoginError(null), []);

  const requiresAuth = requiresPassword || oidcEnabled;

  const value = useMemo<AuthContextValue>(
    () => ({
      requiresAuth,
      requiresPassword,
      oidcEnabled,
      isAuthenticated: !statusLoading && !statusError && (!requiresAuth || cookieSession),
      statusLoading,
      statusError,
      loginLoading,
      loginError,
      login,
      logout,
      clearError,
    }),
    [
      requiresAuth,
      requiresPassword,
      oidcEnabled,
      cookieSession,
      statusLoading,
      statusError,
      loginLoading,
      loginError,
      login,
      logout,
      clearError,
    ],
  );

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export const useAuth = () => {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    throw new Error("useAuth must be used within an AuthProvider");
  }
  return ctx;
};

export function AuthGate({ children, fallback }: { children: ReactNode; fallback: ReactNode }) {
  const { t } = useTranslation();
  const { requiresAuth, isAuthenticated, statusLoading, statusError } = useAuth();
  const { isRemoteMode } = useRemoteMode();

  if (statusLoading) {
    return (
      <div className="bg-background text-muted-foreground flex min-h-screen items-center justify-center">
        <div className="space-y-4 text-center">
          <p>{t("auth:context.checkingAuthentication")}</p>
          <RemoteModeChangeServer />
        </div>
      </div>
    );
  }

  if (statusError) {
    return (
      <div className="bg-background flex min-h-screen flex-col items-center justify-center gap-4 p-6 text-center">
        <p role="alert" className="text-muted-foreground">
          {isRemoteMode
            ? t("settings:remoteMode.connectionFailed", {
                defaultValue:
                  "Could not connect. Check that the server is reachable and has authentication enabled.",
              })
            : t("common:profiles.errors.generic")}
        </p>
        <Button onClick={() => reloadApplication()}>{t("common:retry")}</Button>
        <RemoteModeChangeServer />
      </div>
    );
  }

  if (requiresAuth && !isAuthenticated) {
    return <>{fallback}</>;
  }

  return <>{children}</>;
}
