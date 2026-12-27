import { render, screen } from "@/test/render";
import type { Account, Institution } from "@/lib/types";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { AccountItem } from "./account-item";

const useAccountImage = vi.hoisted(() => vi.fn(() => ({})));
vi.mock("@/lib/entity-image-registry", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/entity-image-registry")>()),
  useAccountImage,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

function renderItem(overrides: Partial<Account> = {}, platform?: Institution) {
  const account = {
    id: "acc-1",
    name: "Checking",
    accountType: "CASH",
    group: "Banks",
    currency: "EUR",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    ...overrides,
  } as Account;
  render(
    <MemoryRouter>
      <AccountItem
        account={account}
        platform={platform}
        onEdit={vi.fn()}
        onDelete={vi.fn()}
        onArchive={vi.fn()}
        onHide={vi.fn()}
      />
    </MemoryRouter>,
  );
}

describe("AccountItem logo", () => {
  it("looks up the linked institution's upload without the institution list", () => {
    renderItem({ platformId: "bank-1" });
    expect(useAccountImage).toHaveBeenCalledWith("acc-1", "bank-1");
  });

  it("shows an uploaded logo without a white tile", async () => {
    useAccountImage.mockReturnValue({ dataUri: "data:image/png;base64,acc" });
    vi.stubGlobal(
      "Image",
      class {
        onload?: () => void;
        set src(_value: string) {
          queueMicrotask(() => this.onload?.());
        }
      },
    );
    try {
      renderItem();
      const image = await screen.findByRole("img", {
        name: "settings:accounts.platform_alt",
      });
      expect(image.getAttribute("src")).toBe("data:image/png;base64,acc");
      expect(image.className).not.toContain("bg-white");
    } finally {
      useAccountImage.mockReturnValue({});
      vi.unstubAllGlobals();
    }
  });

  it("shows the broker's logo for a manual account linked to it", async () => {
    vi.stubGlobal(
      "Image",
      class {
        onload?: () => void;
        set src(_value: string) {
          queueMicrotask(() => this.onload?.());
        }
      },
    );
    try {
      renderItem(
        { platformId: "IBKR" },
        {
          id: "IBKR",
          name: "Interactive Brokers",
          url: "",
          externalId: "x",
          kind: "BROKERAGE",
          logoUrl: "https://logos.test/ibkr.png",
        },
      );
      expect(await screen.findByRole("img", { name: "Interactive Brokers" })).toHaveAttribute(
        "src",
        "https://logos.test/ibkr.png",
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("AccountItem account number", () => {
  it("shows the end of the number after the currency and group", () => {
    renderItem({ accountNumber: "DE89 3704 0044 0532 0130 00" });
    const number = screen.getByTestId("account-item-number");
    expect(number).toHaveTextContent("··3000");
    expect(number).toHaveAttribute("dir", "ltr");
    // Never the whole number.
    expect(screen.queryByText(/3704/)).not.toBeInTheDocument();
  });

  it("shows a broker-synced account's number the same way", () => {
    renderItem({ accountNumber: "U1234001", providerAccountId: "broker-1" });
    expect(screen.getByTestId("account-item-number")).toHaveTextContent("··4001");
  });

  it("shows nothing for an account without a number", () => {
    renderItem({ accountNumber: undefined });
    expect(screen.queryByTestId("account-item-number")).not.toBeInTheDocument();
  });
});

describe("AccountItem include in", () => {
  const labels = () =>
    ["badge_not_in_investments", "badge_not_in_net_worth"].filter((key) =>
      screen.queryByText(`settings:accounts.${key}`),
    );

  it("names the tabs the account is left out of", () => {
    renderItem({ meta: '{"includeIn":{"investments":false}}' });
    expect(labels()).toEqual(["badge_not_in_investments"]);
  });

  it("says nothing about a tab that never counts the account's type", () => {
    renderItem({
      accountType: "CREDIT_CARD",
      meta: '{"includeIn":{"investments":false,"netWorth":false}}',
    });
    expect(labels()).toEqual(["badge_not_in_net_worth"]);
  });
});
