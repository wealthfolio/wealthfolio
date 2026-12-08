import i18n from "i18next";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import {
  createAccount,
  updateAccount,
  deleteAccount,
  restoreBrokerAccount,
  logger,
} from "@/adapters";
import { shouldInvalidateAfterPortfolioUpdate } from "@/lib/query-invalidation";

interface UseAccountMutationsProps {
  onSuccess?: () => void;
}

export function useAccountMutations({ onSuccess = () => undefined }: UseAccountMutationsProps) {
  const queryClient = useQueryClient();

  const handleSuccess = (message?: string) => {
    onSuccess();
    if (message) {
      toast({ title: message, variant: "success" });
    }
  };

  // Account create/update/delete changes portfolio totals (and including/excluding
  // via isArchived/isActive changes holdings), so invalidate everything except the
  // cloud/broker/subscription queries — the same rule the portfolio-update path uses.
  const invalidateAccountDependentQueries = () => {
    queryClient.invalidateQueries({
      predicate: (query) => shouldInvalidateAfterPortfolioUpdate(query.queryKey),
    });
  };

  const handleError = (action: "creating" | "updating" | "deleting") => {
    toast({
      title: i18n.t(`settings:messages.account.${action}Failed`),
      description: i18n.t("activity:import.errors.importErrorDescription"),
      variant: "destructive",
    });
  };

  const createAccountMutation = useMutation({
    mutationFn: createAccount,
    onSuccess: () => {
      handleSuccess(i18n.t("settings:messages.account.created"));
      invalidateAccountDependentQueries();
    },
    onError: (e) => {
      logger.error(`Error creating account: ${e}`);
      handleError("creating");
    },
  });

  const updateAccountMutation = useMutation({
    mutationFn: updateAccount,
    onSuccess: () => {
      handleSuccess();
      invalidateAccountDependentQueries();
    },
    onError: (e) => {
      logger.error(`Error updating account: ${e}`);
      handleError("updating");
    },
  });

  const deleteAccountMutation = useMutation({
    mutationFn: deleteAccount,
    onSuccess: () => {
      handleSuccess();
      invalidateAccountDependentQueries();
    },
    onError: (e) => {
      logger.error(`Error deleting account: ${e}`);
      handleError("deleting");
    },
  });

  const restoreBrokerAccountMutation = useMutation({
    mutationFn: restoreBrokerAccount,
    onSuccess: () => {
      handleSuccess();
      invalidateAccountDependentQueries();
    },
    onError: () => {
      logger.error("Error restoring broker account.");
      toast({
        title: i18n.t("settings:accounts_broker_restore_failed"),
        variant: "destructive",
      });
    },
  });

  return {
    createAccountMutation,
    updateAccountMutation,
    deleteAccountMutation,
    restoreBrokerAccountMutation,
  };
}
