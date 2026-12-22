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
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { AccountTypeIconTile } from "@/components/account-type-icon";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { moveItem } from "@/lib/account-order";
import type { Account } from "@/lib/types";

/** An account or a group of accounts in the order dialog. */
export interface OrderItem {
  id: string;
  name: string;
  icon: ReactNode;
}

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
  return (
    <OrderDialog
      title={t("dashboard:accounts_view.reorder_title")}
      description={t("dashboard:accounts_view.reorder_description")}
      items={accounts.map((account) => ({
        id: account.id,
        name: account.name,
        icon: (
          <AccountTypeIconTile
            accountType={account.accountType}
            accountId={account.id}
            platformId={account.platformId}
            brokerLogo={brokerLogos.get(account.platformId ?? "")}
          />
        ),
      }))}
      onSave={onSave}
      onClose={onClose}
    />
  );
}

/** Orders accounts or groups by dragging or with buttons, and saves once, on Done. */
export function OrderDialog({
  title,
  description,
  items,
  onSave,
  onClose,
}: {
  title: string;
  description: string;
  /** In the order they start from. */
  items: OrderItem[];
  /** Rejects when the order was not saved, after reporting it. */
  onSave: (ids: string[]) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [order, setOrder] = useState(() => items.map((item) => item.id));
  const [saving, setSaving] = useState(false);
  const byId = new Map(items.map((item) => [item.id, item]));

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
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription className="max-sm:px-8">{description}</DialogDescription>
        </DialogHeader>
        <Reorder.Group
          axis="y"
          layoutScroll
          values={order}
          onReorder={setOrder}
          className="bg-card min-h-0 flex-1 overflow-y-auto rounded-lg border p-1 sm:max-h-96"
        >
          {order.map((id, index) => {
            const item = byId.get(id);
            return (
              item && (
                <OrderRow
                  key={id}
                  item={item}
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

function OrderRow({
  item,
  disabled,
  isFirst,
  isLast,
  onMove,
}: {
  item: OrderItem;
  disabled: boolean;
  isFirst: boolean;
  isLast: boolean;
  onMove: (step: -1 | 1) => void;
}) {
  const { t } = useTranslation();
  const controls = useDragControls();
  return (
    <Reorder.Item
      value={item.id}
      dragListener={false}
      dragControls={controls}
      className="bg-card hover:bg-muted/50 flex items-center gap-2.5 rounded-md px-1.5 py-1 select-none active:cursor-grabbing"
      // A mouse drags the row from anywhere but its buttons; a finger only from the
      // handle, so the list still scrolls under it.
      onPointerDown={(event) => {
        if (
          !disabled &&
          event.pointerType === "mouse" &&
          !(event.target as Element).closest("button")
        ) {
          controls.start(event);
        }
      }}
    >
      {/* Keyboards and screen readers use the buttons. touch-none keeps the list
          from scrolling under the finger. */}
      <span
        aria-hidden="true"
        className="text-muted-foreground flex h-8 w-5 shrink-0 cursor-grab touch-none items-center justify-center active:cursor-grabbing"
        onPointerDown={(event) => {
          if (!disabled && event.pointerType !== "mouse") controls.start(event);
        }}
      >
        <GripVertical className="h-4 w-4" />
      </span>
      {item.icon}
      <span className="min-w-0 flex-1 text-sm font-medium break-words">
        <bdi>{item.name}</bdi>
      </span>
      <span className="flex shrink-0">
        <Button
          size="icon"
          variant="ghost"
          className="text-muted-foreground size-9 sm:size-7"
          disabled={disabled || isFirst}
          aria-label={t("settings:market_data_page.move_up", { name: item.name })}
          onClick={() => onMove(-1)}
        >
          <Icons.ChevronUp className="h-4 w-4" />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="text-muted-foreground size-9 sm:size-7"
          disabled={disabled || isLast}
          aria-label={t("settings:market_data_page.move_down", { name: item.name })}
          onClick={() => onMove(1)}
        >
          <Icons.ChevronDown className="h-4 w-4" />
        </Button>
      </span>
    </Reorder.Item>
  );
}
