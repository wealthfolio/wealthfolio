// Shown in place of a screen that has no Remote Mode equivalent (Connect
// login and its device-sync enrollment). Broker sync still runs on the
// server; the phone never signs in to Connect itself.
import { useTranslation } from "react-i18next";
import { Card, CardDescription, CardHeader, CardTitle } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { SettingsHeader } from "@/pages/settings/settings-header";

export function RemoteModeUnavailable({ heading }: { heading: string }) {
  const { t } = useTranslation();
  return (
    <div className="space-y-6">
      <SettingsHeader heading={heading} text="" />
      <Separator />
      <Card>
        <CardHeader className="items-center text-center">
          <div className="bg-muted mb-2 flex h-12 w-12 items-center justify-center rounded-full">
            <Icons.CloudOff className="text-muted-foreground h-6 w-6" />
          </div>
          <CardTitle>
            {t("settings:remoteMode.unavailable.title", {
              defaultValue: "Not available in Remote Mode",
            })}
          </CardTitle>
          <CardDescription>
            {t("settings:remoteMode.unavailable.description", {
              defaultValue:
                "This runs on your server instead. Broker sync is managed on the server; this device does not sign in to it.",
            })}
          </CardDescription>
        </CardHeader>
      </Card>
    </div>
  );
}
