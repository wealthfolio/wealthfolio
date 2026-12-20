import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { GripVertical } from "lucide-react";
import { Reorder, useDragControls } from "motion/react";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { AccountTypeIconTile } from "@/components/account-type-icon";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { moveItem } from "@/lib/account-order";
import type { Account } from "@/lib/types";

/** Orders the accounts by dragging or with buttons, and saves once, on Done. */
export function AccountOrderDialog({
  accounts,
  brokerLogos,
  onSave,
  onClose,
}: {
  /** In the order they start from. */
  accounts: Account[];
  /** By institution id. */
  brokerLogos: ReadonlyMap<string, string | undefined>;
  /** Rejects when the order was not saved, after reporting it. */
  onSave: (accountIds: string[]) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [order, setOrder] = useState(() => accounts.map((account) => account.id));
  const [saving, setSaving] = useState(false);
  const byId = new Map(accounts.map((account) => [account.id, account]));

  const save = async () => {
    setSaving(true);
    try {
      await onSave(order);
      onClose();
    } catch {
      // Already reported; the dialog stays open to try again.
      setSaving(false);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !saving && onClose()}
      useIsMobile={useIsMobileViewport}
    >
      <DialogContent
        className="flex flex-col gap-4 overflow-hidden [--overlay-max-height:85vh] sm:max-w-md"
        mobileClassName="flex flex-col gap-4 overflow-hidden [--overlay-max-height:85vh]"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>{t("dashboard:accounts_view.reorder_title")}</DialogTitle>
          <DialogDescription className="max-sm:px-8">
            {t("dashboard:accounts_view.reorder_description")}
          </DialogDescription>
        </DialogHeader>
        <Reorder.Group
          axis="y"
          layoutScroll
          values={order}
          onReorder={setOrder}
          className="bg-card min-h-0 flex-1 overflow-y-auto rounded-lg border p-1 sm:max-h-96"
        >
          {order.map((id, index) => {
            const account = byId.get(id);
            return (
              account && (
                <AccountOrderRow
                  key={id}
                  account={account}
                  brokerLogo={brokerLogos.get(account.platformId ?? "")}
                  disabled={saving}
                  isFirst={index === 0}
                  isLast={index === order.length - 1}
                  onMove={(step) => setOrder(moveItem(order, index, index + step))}
                />
              )
            );
          })}
        </Reorder.Group>
        <DialogFooter className="shrink-0">
          <Button variant="outline" disabled={saving} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button disabled={saving} onClick={() => void save()}>
            {t("activity:done")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function AccountOrderRow({
  account,
  brokerLogo,
  disabled,
  isFirst,
  isLast,
  onMove,
}: {
  account: Account;
  brokerLogo?: string;
  disabled: boolean;
  isFirst: boolean;
  isLast: boolean;
  onMove: (step: -1 | 1) => void;
}) {
  const { t } = useTranslation();
  const controls = useDragControls();
  return (
    <Reorder.Item
      value={account.id}
      dragListener={false}
      dragControls={controls}
      className="bg-card hover:bg-muted/50 flex items-center gap-2.5 rounded-md px-1.5 py-1"
    >
      {/* Keyboards and screen readers use the buttons. touch-none keeps the list
          from scrolling under the finger. */}
      <span
        aria-hidden="true"
        className="text-muted-foreground flex h-8 w-5 shrink-0 cursor-grab touch-none items-center justify-center select-none active:cursor-grabbing"
        onPointerDown={(event) => {
          if (!disabled) controls.start(event);
        }}
      >
        <GripVertical className="h-4 w-4" />
      </span>
      <AccountTypeIconTile
        accountType={account.accountType}
        accountId={account.id}
        platformId={account.platformId}
        brokerLogo={brokerLogo}
      />
      <span className="min-w-0 flex-1 text-sm font-medium break-words">
        <bdi>{account.name}</bdi>
      </span>
      <span className="flex shrink-0">
        <Button
          size="icon"
          variant="ghost"
          className="text-muted-foreground size-9 sm:size-7"
          disabled={disabled || isFirst}
          aria-label={t("settings:market_data_page.move_up", { name: account.name })}
          onClick={() => onMove(-1)}
        >
          <Icons.ChevronUp className="h-4 w-4" />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="text-muted-foreground size-9 sm:size-7"
          disabled={disabled || isLast}
          aria-label={t("settings:market_data_page.move_down", { name: account.name })}
          onClick={() => onMove(1)}
        >
          <Icons.ChevronDown className="h-4 w-4" />
        </Button>
      </span>
    </Reorder.Item>
  );
}
