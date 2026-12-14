import { useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { toast } from "sonner";

import {
  Button,
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  Icons,
  Input,
  Label,
  Popover,
  PopoverContent,
  PopoverTrigger,
  PrivacyAmount,
  Sheet,
  SheetContent,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
} from "@wealthfolio/ui";

import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";

import { usePayeeBrands, usePayeeMutations, usePayees } from "../hooks/use-payees";
import { payeeNamed, searchKey } from "../lib/payee";
import type { Payee, PayeeBrand, PayeeUsage, UpdatePayee } from "../types/payee";
import { ColorPicker } from "./color-picker";
import { IconPicker } from "./icon-picker";
import { PayeeAvatar } from "./payee-avatar";
import { PayeeMatchingRules } from "./payee-matching-rules";
import { MAX_PAYEE_NAME_LENGTH } from "./payee-picker";

interface PayeeSheetProps {
  /** The payee to show and edit. Without one, the sheet adds a payee. */
  payee?: Payee;
  /** Null when it has no transactions, undefined while that is not known. */
  usage?: PayeeUsage | null;
  baseCurrency: string;
  onClose: () => void;
  /** Merges the payee, into `target` when it is already known. */
  onMerge: (payee: Payee, target?: Payee) => void;
  onDelete: (payee: Payee) => void;
}

/** A payee's totals and profile, and what can be done with it. */
export function PayeeSheet({
  payee,
  usage,
  baseCurrency,
  onClose,
  onMerge,
  onDelete,
}: PayeeSheetProps) {
  const { t } = useTranslation();
  const id = useId();
  const { data: payees = [] } = usePayees();
  const { data: brands = [] } = usePayeeBrands();
  const { create, update } = usePayeeMutations();
  const pending = create.isPending || update.isPending;

  const [name, setName] = useState(payee?.name ?? "");
  const [icon, setIcon] = useState(payee?.icon ?? null);
  const [color, setColor] = useState(payee?.color ?? null);
  const [brandKey, setBrandKey] = useState(payee?.brandKey ?? null);
  const brand = brands.find((candidate) => candidate.key === brandKey);
  const [logoOpen, setLogoOpen] = useState(false);

  const trimmed = name.trim();
  const namesake = trimmed ? payeeNamed(payees, trimmed, payee?.id) : undefined;
  // Only what changed since it was opened is saved, so an edit made elsewhere
  // meanwhile is kept.
  const [opened] = useState(payee);
  const patch: UpdatePayee = {
    ...(trimmed !== opened?.name && { name: trimmed }),
    ...(icon !== (opened?.icon ?? null) && { icon }),
    ...(color !== (opened?.color ?? null) && { color }),
    ...(brandKey !== (opened?.brandKey ?? null) && { brandKey }),
  };
  // A payee saved before names had to differ can still change its looks.
  const nameTaken = !!namesake && patch.name !== undefined;
  const canSave = !pending && trimmed !== "" && !nameTaken && Object.keys(patch).length > 0;

  const save = async () => {
    try {
      // A name that a merged payee had gives the payee it was merged into.
      const added = payee ? undefined : await create.mutateAsync({ name: trimmed, icon, color });
      if (payee) await update.mutateAsync({ id: payee.id, patch });
      toast.success(
        added && added.name !== trimmed
          ? t("spending:payees.belongsTo", { name: trimmed, target: added.name })
          : t("spending:payees.saved", { name: trimmed }),
      );
      onClose();
    } catch {
      // The mutation reports the error; the sheet stays open to try again.
    }
  };

  const renderAvatar = (className: string, src?: string) => (
    <PayeeAvatar
      payee={{
        id: payee?.id,
        name: trimmed,
        icon,
        color,
        brandLogo: brandKey === (payee?.brandKey ?? null) ? payee?.brandLogo : brand?.logo,
      }}
      src={src}
      className={className}
    />
  );

  return (
    <Sheet open onOpenChange={(open) => !open && !pending && onClose()}>
      <SheetContent className="flex w-full flex-col gap-0 overflow-hidden p-0 sm:max-w-md">
        <SheetHeader className="flex-row items-center gap-3 space-y-0 border-b px-6 py-5 pe-14">
          {payee ? (
            // A payee being added has no logo to change yet.
            <button
              type="button"
              className="group focus-visible:ring-ring relative size-10 shrink-0 rounded-full focus-visible:ring-2 focus-visible:outline-none"
              aria-label={t("common:image.change_logo")}
              title={t("common:image.change_logo")}
              disabled={pending}
              onClick={() => setLogoOpen(true)}
            >
              {renderAvatar("size-10")}
              <span className="absolute inset-0 flex items-center justify-center rounded-full bg-black/45 text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100">
                <Icons.ImageUp className="size-4" aria-hidden="true" />
              </span>
            </button>
          ) : (
            renderAvatar("size-10")
          )}
          <SheetTitle dir="auto" className="min-w-0 truncate">
            {payee ? payee.name : t("spending:payees.addAction")}
          </SheetTitle>
        </SheetHeader>
        <form
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            if (canSave) void save();
          }}
        >
          <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-6 py-5">
            {payee && <PayeeDetails payee={payee} usage={usage} currency={baseCurrency} />}
            <Field id={`${id}-name`} label={t("common:name")}>
              <Input
                id={`${id}-name`}
                dir="auto"
                value={name}
                maxLength={MAX_PAYEE_NAME_LENGTH}
                onChange={(event) => setName(event.target.value)}
                aria-invalid={nameTaken}
                aria-describedby={nameTaken ? `${id}-taken` : undefined}
              />
              {nameTaken && (
                <div
                  id={`${id}-taken`}
                  role="alert"
                  className="text-destructive flex flex-wrap items-center gap-x-2 text-xs"
                >
                  {t("spending:payees.nameTaken")}
                  {payee && (
                    <Button
                      type="button"
                      variant="link"
                      className="h-auto p-0 text-xs"
                      onClick={() => onMerge(payee, namesake)}
                    >
                      {t("spending:payees.mergeWithIt")}
                    </Button>
                  )}
                </div>
              )}
            </Field>
            {payee && (
              <Field id={`${id}-brand`} label={t("spending:payees.brand")}>
                <BrandPicker
                  id={`${id}-brand`}
                  brands={brands}
                  selected={brand}
                  onChange={setBrandKey}
                />
                <p className="text-muted-foreground text-xs">{t("spending:payees.brandHint")}</p>
              </Field>
            )}
            <Field label={t("spending:category.icon")}>
              <IconPicker value={icon} onChange={setIcon} accent={color} />
            </Field>
            <Field label={t("spending:category.color")}>
              <div className="flex items-center gap-3">
                <ColorPicker value={color ?? undefined} onChange={setColor} />
                {color && (
                  <Button type="button" variant="ghost" size="sm" onClick={() => setColor(null)}>
                    {t("spending:payees.clearColor")}
                  </Button>
                )}
              </div>
            </Field>
            {payee && <PayeeMatchingRules payee={payee} />}
            {payee && (
              <div className="flex flex-wrap gap-2 border-t pt-5">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={payees.length < 2}
                  onClick={() => onMerge(payee)}
                >
                  {t("spending:payees.merge")}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="text-destructive hover:text-destructive"
                  onClick={() => onDelete(payee)}
                >
                  {t("common:delete")}
                </Button>
              </div>
            )}
          </div>
          <SheetFooter className="border-t px-6 py-4">
            <Button type="button" variant="outline" disabled={pending} onClick={onClose}>
              {t("common:cancel")}
            </Button>
            <Button type="submit" disabled={!canSave}>
              {t(payee ? "common:save" : "spending:payees.addAction")}
            </Button>
          </SheetFooter>
        </form>
        {payee && logoOpen && (
          <EntityImageDialog
            open
            onOpenChange={setLogoOpen}
            entityType="payee"
            entityId={payee.id}
            role="logo"
            description={payee.name}
            renderCurrent={renderAvatar}
            renderCandidate={(src, className) => renderAvatar(className, src)}
          />
        )}
      </SheetContent>
    </Sheet>
  );
}

/** `id` is the control's, if it takes one; its label's ends in "-label". */
function Field({ id, label, children }: { id?: string; label: string; children: ReactNode }) {
  return (
    <div className="space-y-2">
      <Label id={id && `${id}-label`} htmlFor={id}>
        {label}
      </Label>
      {children}
    </div>
  );
}

function PayeeDetails({
  payee,
  usage,
  currency,
}: {
  payee: Payee;
  usage?: PayeeUsage | null;
  currency: string;
}) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  if (usage === null) {
    return <p className="text-muted-foreground text-sm">{t("spending:payees.unused")}</p>;
  }
  const link = "text-foreground text-xs font-medium underline-offset-4 hover:underline";
  return (
    <section className="space-y-3">
      {usage && (
        <dl className="grid grid-cols-2 gap-3">
          <Stat label={t("spending:cashFlow.spending")}>
            <PrivacyAmount value={usage.spent} currency={currency} />
          </Stat>
          <Stat label={t("spending:cashFlow.income")}>
            <PrivacyAmount value={usage.income} currency={currency} />
          </Stat>
          <Stat label={t("spending:payees.transactions")}>{usage.transactionCount}</Stat>
          <Stat label={t("spending:payees.lastTransaction")}>
            {formatDate(usage.lastDate, { month: "short", day: "numeric", year: "numeric" })}
          </Stat>
        </dl>
      )}
      {usage?.missingRates && (
        <p className="text-muted-foreground text-xs">{t("spending:payees.missingRates")}</p>
      )}
      {usage && usage.importedNames.length > 0 && (
        <div className="text-xs">
          <h3 className="text-muted-foreground">{t("spending:payees.importedNames")}</h3>
          <ul className="mt-1 max-h-32 space-y-0.5 overflow-y-auto">
            {usage.importedNames.map((name) => (
              <li key={name} dir="auto" className="break-words rtl:text-right">
                {name}
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-wrap gap-4">
        <Link to={`/activities?tab=spending&payees=${payee.id}`} className={link}>
          {t("spending:payees.openTransactions")}
        </Link>
      </div>
    </section>
  );
}

function Stat({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="min-w-0">
      <dt className="text-muted-foreground text-xs">{label}</dt>
      <dd className="truncate text-sm font-semibold tabular-nums">{children}</dd>
    </div>
  );
}

function BrandPicker({
  id,
  brands,
  selected,
  onChange,
}: {
  id: string;
  brands: PayeeBrand[];
  selected?: PayeeBrand;
  onChange: (key: string | null) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const needle = searchKey(search);
  const found = brands.filter((brand) => searchKey(brand.name).includes(needle));
  const choose = (key: string | null) => {
    onChange(key);
    setOpen(false);
  };
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            id={id}
            type="button"
            variant="field"
            className="w-full justify-between"
            aria-labelledby={`${id}-label ${id}`}
          />
        }
      >
        <span className="flex min-w-0 items-center gap-2">
          {selected && <PayeeAvatar payee={toAvatar(selected)} className="size-5" />}
          <span className="truncate">{selected?.name ?? t("spending:payees.noBrand")}</span>
        </span>
        <Icons.ChevronDown className="ms-2 h-4 w-4 shrink-0 opacity-50" aria-hidden="true" />
      </PopoverTrigger>
      <PopoverContent className="w-70 p-0" align="start">
        <Command shouldFilter={false}>
          <CommandInput
            placeholder={t("spending:payees.searchBrands")}
            value={search}
            onValueChange={setSearch}
          />
          <CommandList>
            {found.length === 0 && (
              <p className="text-muted-foreground p-3 text-center text-xs">
                {t("spending:payees.noBrandMatch")}
              </p>
            )}
            <CommandGroup>
              {needle === "" && (
                <CommandItem value="__none__" onSelect={() => choose(null)}>
                  {t("spending:payees.noBrand")}
                </CommandItem>
              )}
              {found.map((brand) => (
                <CommandItem
                  key={brand.key}
                  value={brand.key}
                  onSelect={() => choose(brand.key)}
                  className="flex items-center gap-2"
                >
                  <PayeeAvatar payee={toAvatar(brand)} />
                  <span className="min-w-0 flex-1 truncate">{brand.name}</span>
                  {brand.key === selected?.key && (
                    <Icons.Check className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  )}
                </CommandItem>
              ))}
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

const toAvatar = ({ name, logo }: PayeeBrand) => ({ name, brandLogo: logo });
