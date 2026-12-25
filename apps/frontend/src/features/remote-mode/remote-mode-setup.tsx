// First-run Remote Mode screen. Shown by `RemoteModeGate` before any
// profile or settings load, only in a web build running inside the Tauri
// shell. This build can only connect to a server: it has no local backend
// (the web adapter talks HTTP to a configured origin; there is no local
// SQLite behind `tauri://localhost`), so Local mode is not offered here —
// offering it led to an error boundary. Local data lives in the standard
// desktop build, which does not show this screen.
import {
  isPublicHttpUrl,
  normalizeRemoteBaseUrl,
  requiresInsecureOriginConfirm,
  validateRemoteServer,
  type RemoteServerProbe,
} from "../../adapters/web/remote-base-url";
import {
  ApplicationShell,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Input,
  Label,
} from "@wealthfolio/ui";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";

interface RemoteModeSetupProps {
  /** The user chose Remote mode with a validated server origin. */
  onRemote: (baseUrl: string) => Promise<void> | void;
  /** Why the setup screen is showing instead of a stored server, e.g. a
   * corrupt stored address that was cleared. Shown once, until edited. */
  initialError?: string | null;
}

export function RemoteModeSetup({ onRemote, initialError }: RemoteModeSetupProps) {
  const { t } = useTranslation();
  const [url, setUrl] = useState("");
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [probe, setProbe] = useState<RemoteServerProbe | null>(null);
  const [checkedUrl, setCheckedUrl] = useState<string | null>(null);
  const [insecureConfirmed, setInsecureConfirmed] = useState(false);
  const [error, setError] = useState<string | null>(initialError ?? null);

  const needsInsecureConfirm = checkedUrl !== null && requiresInsecureOriginConfirm(checkedUrl);

  const handleCheck = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setError(null);
    setProbe(null);
    setCheckedUrl(null);
    setInsecureConfirmed(false);
    const normalized = normalizeRemoteBaseUrl(url);
    if (!normalized.ok) {
      setError(normalized.error);
      return;
    }
    if (isPublicHttpUrl(normalized.url)) {
      setError(
        t("settings:remoteMode.publicHttpRejected", {
          defaultValue:
            "Use https:// for a server outside your home network. Plain http is only allowed on your own network.",
        }),
      );
      return;
    }
    setChecking(true);
    try {
      const result = await validateRemoteServer(normalized.url);
      if (!result.requiresPassword && !result.oidcEnabled) {
        setError(
          t("settings:remoteMode.setup.authRequired", {
            defaultValue:
              "Enable password or single sign-on authentication on this server to use Remote Mode.",
          }),
        );
        return;
      }
      setProbe(result);
      setCheckedUrl(normalized.url);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not reach that server.");
    } finally {
      setChecking(false);
    }
  };

  const handleConnect = async () => {
    if (!checkedUrl) return;
    setSaving(true);
    setError(null);
    try {
      await onRemote(checkedUrl);
    } catch {
      // Saving to the secure store failed: say so instead of leaving the
      // user on this screen with no error and no saved server.
      setError(
        t("settings:remoteMode.setup.saveFailed", {
          defaultValue: "Could not save the server address. Try again.",
        }),
      );
    } finally {
      setSaving(false);
    }
  };

  return (
    <ApplicationShell className="fixed inset-0 flex items-center justify-center overflow-y-auto p-6">
      <div className="w-full max-w-md">
        <Card className="w-full border-none bg-transparent shadow-none">
          <CardHeader className="space-y-4 text-center">
            <div className="space-y-2">
              <CardTitle>
                {t("settings:remoteMode.setup.title", {
                  defaultValue: "Where is your Wealthfolio data?",
                })}
              </CardTitle>
              <CardDescription>
                {t("settings:remoteMode.setup.description", {
                  defaultValue:
                    "Connect to a Wealthfolio server you run yourself. Your data stays on your server.",
                })}
              </CardDescription>
            </div>
          </CardHeader>
          <CardContent>
            <div className="space-y-6">
              <form className="space-y-4" onSubmit={handleCheck}>
                <div className="space-y-2">
                  <Label htmlFor="remote-server-url">
                    {t("settings:remoteMode.setup.serverUrlLabel", {
                      defaultValue: "Server address",
                    })}
                  </Label>
                  <Input
                    data-testid="remote-server-url-input"
                    id="remote-server-url"
                    type="text"
                    inputMode="url"
                    autoCapitalize="off"
                    autoCorrect="off"
                    spellCheck={false}
                    value={url}
                    onChange={(event) => {
                      setUrl(event.target.value);
                      setError(null);
                      setProbe(null);
                      setCheckedUrl(null);
                    }}
                    disabled={checking || saving}
                    placeholder={t("settings:remoteMode.setup.serverUrlPlaceholder", {
                      defaultValue: "https://wealth.example.com",
                    })}
                    className="h-12 rounded-full shadow-none"
                  />
                </div>
                {error ? (
                  <p className="text-destructive text-sm" role="alert">
                    {error}
                  </p>
                ) : null}
                <Button
                  data-testid="remote-server-check-button"
                  type="submit"
                  variant="outline"
                  className="w-full"
                  disabled={checking || saving || !url.trim()}
                >
                  {checking
                    ? t("settings:remoteMode.setup.checking", { defaultValue: "Checking…" })
                    : t("settings:remoteMode.setup.checkServer", {
                        defaultValue: "Check server",
                      })}
                </Button>
              </form>

              {probe && checkedUrl ? (
                <div className="space-y-4">
                  <p className="text-sm" role="status">
                    {t("settings:remoteMode.setup.serverFound", {
                      defaultValue: "Found a Wealthfolio server at {{url}}.",
                      url: checkedUrl,
                    })}{" "}
                    {probe.requiresPassword
                      ? t("settings:remoteMode.setup.authPassword", {
                          defaultValue: "It asks for a password.",
                        })
                      : t("settings:remoteMode.setup.authOidc", {
                          defaultValue: "It signs in with single sign-on.",
                        })}
                  </p>
                  {needsInsecureConfirm ? (
                    <label className="flex cursor-pointer items-start gap-2 text-sm">
                      <Checkbox
                        checked={insecureConfirmed}
                        onCheckedChange={(checked) => setInsecureConfirmed(checked === true)}
                        disabled={saving}
                      />
                      <span>
                        {t("settings:remoteMode.setup.insecureConfirm", {
                          defaultValue:
                            "This connection is not encrypted (http on your home network). I understand my data will travel unencrypted.",
                        })}
                      </span>
                    </label>
                  ) : null}
                  <Button
                    data-testid="remote-server-connect-button"
                    type="button"
                    className="w-full"
                    disabled={saving || (needsInsecureConfirm && !insecureConfirmed)}
                    onClick={handleConnect}
                  >
                    {saving
                      ? t("settings:remoteMode.setup.connecting", { defaultValue: "Connecting…" })
                      : t("settings:remoteMode.setup.connect", {
                          defaultValue: "Connect to this server",
                        })}
                  </Button>
                  <p className="text-muted-foreground text-center text-xs">
                    {t("settings:remoteMode.setup.signInNext", {
                      defaultValue: "You will sign in to the server on the next screen.",
                    })}
                  </p>
                </div>
              ) : null}

              <p className="text-muted-foreground text-center text-xs">
                {t("settings:remoteMode.setup.desktopAppNote", {
                  defaultValue:
                    "To keep data on this device instead, use the standard Wealthfolio desktop app.",
                })}
              </p>
            </div>
          </CardContent>
        </Card>
      </div>
    </ApplicationShell>
  );
}
