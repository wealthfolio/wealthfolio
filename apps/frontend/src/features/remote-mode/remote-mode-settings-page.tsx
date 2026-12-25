// Settings page for Remote Mode: shows the current mode and server, and the
// way out — disconnecting clears the stored server + mode from the Tauri
// secure store and returns to the first-run mode-choice screen. Changing to
// a different server goes through the same disconnect; the setup screen
// re-validates the new address before it is stored.
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button, Card, CardContent, CardDescription, CardHeader, CardTitle } from "@wealthfolio/ui";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { SettingsHeader } from "@/pages/settings/settings-header";
import { useRemoteMode } from "./remote-mode-context";

export default function RemoteModeSettingsPage() {
  const { t } = useTranslation();
  const { baseUrl, canUseRemoteMode, disconnect } = useRemoteMode();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleDisconnect = async () => {
    setBusy(true);
    setError(null);
    try {
      await disconnect();
    } catch {
      setError(
        t("settings:remoteMode.settings.disconnectFailed", {
          defaultValue: "Could not disconnect. Try again.",
        }),
      );
      setBusy(false);
    }
  };

  // The entry is only listed when the build can offer Remote Mode; reaching
  // the page any other way is a dead end, not an error.
  if (!canUseRemoteMode) {
    return (
      <div className="space-y-6">
        <SettingsHeader
          heading={t("settings:remoteMode.settings.title", {
            defaultValue: "Remote server",
          })}
          text={t("settings:remoteMode.settings.unavailable", {
            defaultValue: "Remote Mode is only available in the mobile app.",
          })}
        />
        <Separator />
      </div>
    );
  }

  // This page is only reachable in Remote Mode: the gate only renders the
  // app once a remote server is stored, and every other build hits the
  // "unavailable" branch above. There is no Local branch to render here —
  // the local title/description and "Connect to a server" button used to
  // live here, but no reachable state ever showed them.
  return (
    <div className="space-y-6">
      <SettingsHeader
        heading={t("settings:remoteMode.settings.title", {
          defaultValue: "Remote server",
        })}
        text={t("settings:remoteMode.settings.description", {
          defaultValue: "Where this app keeps its data.",
        })}
      />
      <Separator />
      <Card>
        <CardHeader>
          <CardTitle>
            {t("settings:remoteMode.settings.remoteTitle", {
              defaultValue: "Connected to a server",
            })}
          </CardTitle>
          <CardDescription>
            {t("settings:remoteMode.settings.remoteDescription", {
              defaultValue:
                "All data comes from your server. Connect login, device sync, and app updates are not available in Remote Mode; broker sync runs on the server.",
            })}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          {baseUrl ? (
            <p className="font-mono text-sm break-all" data-testid="remote-server-url">
              {baseUrl}
            </p>
          ) : null}
          {error ? (
            <p className="text-destructive text-sm" role="alert">
              {error}
            </p>
          ) : null}
          <Button
            data-testid="remote-server-disconnect-button"
            type="button"
            variant="outline"
            disabled={busy}
            onClick={handleDisconnect}
          >
            {t("settings:remoteMode.settings.disconnect", {
              defaultValue: "Disconnect from this server",
            })}
          </Button>
          <p className="text-muted-foreground text-xs">
            {t("settings:remoteMode.settings.disconnectNote", {
              defaultValue:
                "Disconnecting forgets the server address and shows the setup screen again. Nothing is deleted from the server.",
            })}
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
