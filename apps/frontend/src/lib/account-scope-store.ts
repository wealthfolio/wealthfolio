import type { AccountScope } from "@/lib/types";
import { create } from "zustand";

interface AccountScopeState {
  scope: AccountScope;
  setScope: (scope: AccountScope) => void;
}

/**
 * Session-scoped account/portfolio selection shared by insights, holdings and
 * income. Deliberately not persisted: the selection resets on relaunch.
 */
export const useAccountScopeStore = create<AccountScopeState>()((set) => ({
  scope: { type: "all" },
  setScope: (scope) => set({ scope }),
}));
