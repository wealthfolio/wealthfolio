import { ActivitySplitReviewProvider } from "@/features/spending/components/activity-split-review-provider";
import { ProfileShell } from "@/features/profiles/profile-shell";
import { RemoteModeGate } from "@/features/remote-mode/remote-mode-gate";
import { NativeDatabaseGate } from "@/features/database-recovery/native-database-gate";
import { isWeb } from "@/adapters";
import { AddonCallbackPage, isAddonCallbackPage } from "@/addons/addon-callback-page";
import { AddonExternalUrlConfirmDialog } from "@/addons/addon-external-url-confirm-dialog";
import { AddonRedirectListener } from "@/addons/addon-redirect-listener";
import { AddonRuntimeLoader } from "@/addons/addon-runtime-loader";
import { setAddonQueryClient } from "@/addons/addons-runtime-context";
import { EntityImageRegistrySync } from "@/components/entity-image-registry-sync";
import { Toaster } from "@/components/sonner";
import { AuthGate, AuthProvider } from "@/context/auth-context";
import { EventDialogProvider } from "@/features/spending/components/event-dialog-provider";
import { SuggestedPayeeRulesProvider } from "@/features/spending/components/suggested-payee-rules";
import { WealthfolioConnectProvider } from "@/features/wealthfolio-connect";
import { useAndroidSystemBars } from "@/hooks/use-android-system-bars";
import { useChartPressHold } from "@/hooks/use-chart-press-hold";
import { AppDirectionProvider } from "@/i18n/direction";
import { SettingsProvider } from "@/lib/settings-provider";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { TooltipProvider } from "@wealthfolio/ui";
import { MotionConfig } from "motion/react";
import { useState } from "react";
import { PrivacyProvider } from "./context/privacy-context";
import { LoginPage } from "./pages/auth/login-page";
import { AppRoutes } from "./routes";

function App() {
  useAndroidSystemBars();
  useChartPressHold();
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: {
            refetchOnWindowFocus: false,
            staleTime: 5 * 60 * 1000,
            // Phone screens kept under the one on top pause their queries while
            // hidden; keep that data long enough for the user to come back to it.
            gcTime: 30 * 60 * 1000,
            retry: false,
          },
        },
      }),
  );

  const isWebEnv = isWeb;

  // A sign-in provider sent the user back to an addon in a new tab. This page
  // only hands the result to the tab where the addon waits: it starts no
  // second copy of the app, so no sign-in, profile or addon loads here.
  if (isWebEnv && isAddonCallbackPage(window.location.pathname)) {
    return (
      <AppDirectionProvider>
        <AddonCallbackPage />
      </AppDirectionProvider>
    );
  }

  setAddonQueryClient(queryClient as unknown as Parameters<typeof setAddonQueryClient>[0]);

  const content = (
    <SettingsProvider>
      <WealthfolioConnectProvider>
        <PrivacyProvider>
          <TooltipProvider>
            <Toaster mobileOffset={{ top: "68px" }} closeButton expand={false} />
            <AddonRuntimeLoader />
            <AddonExternalUrlConfirmDialog />
            <AddonRedirectListener />
            <ActivitySplitReviewProvider>
              <EventDialogProvider>
                <SuggestedPayeeRulesProvider>
                  <EntityImageRegistrySync />
                  <AppRoutes />
                </SuggestedPayeeRulesProvider>
              </EventDialogProvider>
            </ActivitySplitReviewProvider>
          </TooltipProvider>
        </PrivacyProvider>
      </WealthfolioConnectProvider>
    </SettingsProvider>
  );

  return (
    <AppDirectionProvider>
      <MotionConfig reducedMotion="user">
        <QueryClientProvider client={queryClient}>
          {/* Remote Mode gate first: in a web build inside the Tauri shell it
              decides Local vs Remote (and installs the remote origin) before
              any auth, profile, or settings load can run. */}
          <RemoteModeGate>
            <AuthProvider>
              {isWebEnv ? (
                <AuthGate fallback={<LoginPage />}>
                  <ProfileShell>
                    <NativeDatabaseGate>{content}</NativeDatabaseGate>
                  </ProfileShell>
                </AuthGate>
              ) : (
                <ProfileShell>
                  <NativeDatabaseGate>{content}</NativeDatabaseGate>
                </ProfileShell>
              )}
            </AuthProvider>
          </RemoteModeGate>
        </QueryClientProvider>
      </MotionConfig>
    </AppDirectionProvider>
  );
}

export default App;
