import i18n from "i18next";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { createAccount, updateAccount, deleteAccount, logger } from "@/adapters";
import type { Account } from "@/lib/types";
import { shouldInvalidateAfterPortfolioUpdate } from "@/lib/query-invalidation";

interface UseAccountMutationsProps {
  /** Gets the account when one was saved. */
  onSuccess?: (saved?: Account) => void;
}

export function useAccountMutations({ onSuccess = () => undefined }: UseAccountMutationsProps) {
  const queryClient = useQueryClient();

  const handleSuccess = (message?: string, saved?: Account) => {
    onSuccess(saved);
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
    onSuccess: (account) => {
      handleSuccess(i18n.t("settings:messages.account.created"), account);
      invalidateAccountDependentQueries();
    },
    onError: (e) => {
      logger.error(`Error creating account: ${e}`);
      handleError("creating");
    },
  });

  const updateAccountMutation = useMutation({
    mutationFn: updateAccount,
    onSuccess: (account) => {
      handleSuccess(undefined, account);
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

  return {
    createAccountMutation,
    updateAccountMutation,
    deleteAccountMutation,
  };
}
