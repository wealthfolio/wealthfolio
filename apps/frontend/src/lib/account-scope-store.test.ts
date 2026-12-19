// @vitest-environment jsdom
import { useAccountScopeStore } from "@/lib/account-scope-store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const initialState = useAccountScopeStore.getState();

describe("account scope store", () => {
  beforeEach(() => {
    useAccountScopeStore.setState(initialState, true);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("starts on the all-accounts scope", () => {
    expect(useAccountScopeStore.getState().scope).toEqual({ type: "all" });
  });

  it("shares the scope with every other reader", () => {
    useAccountScopeStore.getState().setScope({ type: "account", accountId: "acc-1" });

    expect(useAccountScopeStore.getState().scope).toEqual({
      type: "account",
      accountId: "acc-1",
    });
  });

  it("keeps the selection in memory only", () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem");

    useAccountScopeStore.getState().setScope({ type: "portfolio", portfolioId: "p-1" });

    expect(setItem).not.toHaveBeenCalled();
  });
});
