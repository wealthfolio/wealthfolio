import { Button } from "@wealthfolio/ui/components/ui/button";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useRemoteMode } from "./remote-mode-context";

export function RemoteModeChangeServer() {
  const { t } = useTranslation();
  const { isRemoteMode, disconnect } = useRemoteMode();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  if (!isRemoteMode) return null;

  const changeServer = async () => {
    setBusy(true);
    setFailed(false);
    try {
      await disconnect();
    } catch {
      setFailed(true);
      setBusy(false);
    }
  };

  return (
    <div className="space-y-2">
      <Button variant="outline" type="button" onClick={changeServer} disabled={busy}>
        {t("settings:remoteMode.changeServer", { defaultValue: "Change server" })}
      </Button>
      {failed ? (
        <p className="text-destructive text-sm" role="alert">
          {t("settings:remoteMode.settings.disconnectFailed", {
            defaultValue: "Could not disconnect. Try again.",
          })}
        </p>
      ) : null}
    </div>
  );
}
