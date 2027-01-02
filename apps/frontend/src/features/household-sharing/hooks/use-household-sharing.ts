import {
  claimHouseholdPartnerPairing,
  getHouseholdSharedNetWorth,
  pollHouseholdPartnerPairing,
  publishHouseholdSharedBalances,
  revokeHouseholdShareGrant,
  startHouseholdPartnerPairing,
  updateHouseholdSharedAccounts,
  type HouseholdPairingPollResult,
  type SharedAccountSelectionInput,
} from "@/adapters";
import { backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useTranslation } from "react-i18next";

export const HOUSEHOLD_SHARING_URL = "/connect/household";

export function useHouseholdSharedNetWorth(enabled = true) {
  return useQuery({
    queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH],
    queryFn: getHouseholdSharedNetWorth,
    enabled,
    staleTime: 30_000,
    retry: false,
  });
}

export function useStartHouseholdPartnerPairing() {
  const queryClient = useQueryClient();
  const { t } = useTranslation();

  return useMutation({
    mutationFn: ({
      recipientUserId,
      accounts,
    }: {
      recipientUserId: string;
      accounts: SharedAccountSelectionInput[];
    }) => startHouseholdPartnerPairing(recipientUserId, accounts),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
    },
    onError: (error) => {
      toast({
        title: t("connect:householdSharing.toasts.pairingStartError"),
        description: backendErrorText(error, t),
        variant: "destructive",
      });
    },
  });
}

export function useClaimHouseholdPartnerPairing() {
  const queryClient = useQueryClient();
  const { t } = useTranslation();

  return useMutation({
    mutationFn: (inviteToken: string) => claimHouseholdPartnerPairing(inviteToken),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
    },
    onError: (error) => {
      toast({
        title: t("connect:householdSharing.toasts.claimError"),
        description: backendErrorText(error, t),
        variant: "destructive",
      });
    },
  });
}

export function usePollHouseholdPartnerPairing(sessionId: string | null, enabled: boolean) {
  return useQuery<HouseholdPairingPollResult>({
    queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH, "pairing", sessionId],
    queryFn: () => pollHouseholdPartnerPairing(sessionId ?? ""),
    enabled: enabled && Boolean(sessionId),
    refetchInterval: (query) => {
      if (query.state.status === "error") {
        return false;
      }
      const data = query.state.data;
      if (
        data &&
        (data.activated ||
          data.status === "completed" ||
          data.status === "cancelled" ||
          data.status === "expired" ||
          data.grantState === "revoked")
      ) {
        return false;
      }
      return 2000;
    },
    retry: false,
  });
}

export function useUpdateHouseholdSharedAccounts() {
  const queryClient = useQueryClient();
  const { t } = useTranslation();

  return useMutation({
    mutationFn: ({
      grantId,
      accounts,
    }: {
      grantId: string;
      accounts: SharedAccountSelectionInput[];
    }) => updateHouseholdSharedAccounts(grantId, accounts),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
      toast({
        title: t("connect:householdSharing.toasts.accountsUpdated"),
        variant: "success",
      });
    },
    onError: (error) => {
      toast({
        title: t("connect:householdSharing.toasts.updateError"),
        description: backendErrorText(error, t),
        variant: "destructive",
      });
    },
  });
}

export function usePublishHouseholdSharedBalances() {
  const queryClient = useQueryClient();
  const { t } = useTranslation();

  return useMutation({
    mutationFn: publishHouseholdSharedBalances,
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
      toast({
        title: t("connect:householdSharing.toasts.refreshed"),
        variant: "success",
      });
    },
    onError: (error) => {
      toast({
        title: t("connect:householdSharing.toasts.refreshError"),
        description: backendErrorText(error, t),
        variant: "destructive",
      });
    },
  });
}

export function useRevokeHouseholdShareGrant() {
  const queryClient = useQueryClient();
  const { t } = useTranslation();

  return useMutation({
    mutationFn: ({ grantId, reason }: { grantId: string; reason?: string }) =>
      revokeHouseholdShareGrant(grantId, reason),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
      toast({
        title: t("connect:householdSharing.toasts.revoked"),
        variant: "success",
      });
    },
    onError: (error) => {
      toast({
        title: t("connect:householdSharing.toasts.revokeError"),
        description: backendErrorText(error, t),
        variant: "destructive",
      });
    },
  });
}
