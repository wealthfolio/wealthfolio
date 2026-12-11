import type { NumberFormatting } from "@wealthfolio/ui";
import {
  Alert,
  AlertDescription,
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  useDateFormatting,
  Spinner,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { useEntityImageMutations } from "@/hooks/use-entity-images";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { useEntityImage, type EntityImageSlot } from "@/lib/entity-image-registry";
import {
  LogoImageError,
  normalizeEntityImage,
  type LogoImageErrorCode,
  type NormalizedLogoImage,
} from "@/lib/normalize-entity-image";
import { cn, formatDate } from "@/lib/utils";
import { EntityImageDropzone } from "./entity-image-dropzone";

export interface EntityImageDialogProps extends EntityImageSlot {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Names the owner under the title. */
  description?: string | null;
  /** An asset's display code, for the optimistic index entry. */
  displayCode?: string | null;
  /** The image the owner shows now, with its whole fallback chain. */
  renderCurrent: (className: string) => ReactNode;
  /** The chosen image inside the drop target. */
  renderCandidate: (src: string, className: string) => ReactNode;
  /** More previews below the picker; `src` is the chosen image, if any. */
  renderPreview?: (src: string | undefined) => ReactNode;
}

type DialogState =
  | { status: "idle" }
  | { status: "processing" }
  | { status: "ready"; candidate: NormalizedLogoImage; originalBytes: number }
  | { status: "error"; code: LogoImageErrorCode };

const formatBytes = (bytes: number, numbers: NumberFormatting) =>
  bytes < 1024 * 1024
    ? `${numbers.formatDecimal(Math.max(1, Math.round(bytes / 1024)))} KB`
    : `${numbers.formatDecimal(bytes / (1024 * 1024), { minimumFractionDigits: 1, maximumFractionDigits: 1 })} MB`;

/** One upload dialog for every uploaded image: asset, platform, account and payee logos, goal covers. */
export function EntityImageDialog({ open, onOpenChange, ...bodyProps }: EntityImageDialogProps) {
  const isMobile = useIsMobileViewport();
  // Held here so the dialog stays open while a save or reset runs: its end
  // closes the dialog, which could by then be one opened again.
  const { setImage, resetImage } = useEntityImageMutations();
  const isBusy = setImage.isPending || resetImage.isPending;
  return (
    <Dialog
      open={open}
      onOpenChange={(next, details) => {
        if (!next && isBusy) {
          details.cancel();
          return;
        }
        onOpenChange(next);
      }}
      useIsMobile={useIsMobileViewport}
    >
      <DialogContent
        className="sm:max-w-lg"
        mobileClassName="flex flex-col gap-0 overflow-hidden p-0 [--overlay-max-height:90dvh]"
        data-testid="entity-image-dialog"
        showCloseButton={!isBusy}
      >
        <EntityImageDialogBody
          {...bodyProps}
          setImage={setImage}
          resetImage={resetImage}
          isMobile={isMobile}
          onClose={() => onOpenChange(false)}
        />
      </DialogContent>
    </Dialog>
  );
}

type BodyProps = Omit<EntityImageDialogProps, "open" | "onOpenChange"> &
  ReturnType<typeof useEntityImageMutations> & {
    isMobile: boolean;
    onClose: () => void;
  };

/** Mounted only while the dialog is open, so its state starts fresh on every open. */
function EntityImageDialogBody({
  entityType,
  entityId,
  role,
  description,
  displayCode,
  renderCurrent,
  renderCandidate,
  renderPreview,
  setImage,
  resetImage,
  isMobile,
  onClose,
}: BodyProps) {
  const { t } = useTranslation("common");
  const numbers = useNumberFormatting();
  const dateFormatting = useDateFormatting();
  const slot = { entityType, entityId, role };
  const existing = useEntityImage(slot);
  const hasCustom = !!existing.ref;

  const [state, setState] = useState<DialogState>({ status: "idle" });

  const isBusy = setImage.isPending || resetImage.isPending;
  const isReady = state.status === "ready";
  // Covers fill their column, which shrinks to fit a phone at any text size. (Not max-w-full:
  // globals.css replaces max-width on small screens.) The drop zone matches.
  const imageClassName = role === "logo" ? "size-20" : "aspect-[70/29] w-full rounded-lg";
  const columnClassName = cn(
    "flex min-w-0 flex-col items-center gap-2",
    role === "cover" && "w-28 sm:w-40",
  );

  const handleFile = (file: File) => {
    setState({ status: "processing" });
    normalizeEntityImage(file, role).then(
      (candidate) => setState({ status: "ready", candidate, originalBytes: file.size }),
      (error: unknown) =>
        setState({
          status: "error",
          code: error instanceof LogoImageError ? error.code : "decode_failed",
        }),
    );
  };

  const handleSave = async () => {
    if (state.status !== "ready") return;
    try {
      await setImage.mutateAsync({ ...slot, dataBase64: state.candidate.dataBase64, displayCode });
      onClose();
    } catch {
      // The hook reports the error; the dialog stays open to try again.
    }
  };

  const handleReset = async () => {
    try {
      await resetImage.mutateAsync(slot);
      onClose();
    } catch {
      // The hook reports the error; the dialog stays open to try again.
    }
  };

  const errorKey = (code: LogoImageErrorCode) =>
    code === "encode_failed" ? `image.error_encode_failed_${role}` : `image.error_${code}`;

  return (
    <>
      <DialogHeader className={cn(isMobile && "border-b px-6 py-4")}>
        <DialogTitle>{t(`image.title_${entityType}`)}</DialogTitle>
        {/* An unclipped name keeps its own direction in right-to-left text. */}
        {description ? (
          <DialogDescription>
            <bdi>{description}</bdi>
          </DialogDescription>
        ) : null}
      </DialogHeader>

      <div
        className={cn(
          "min-w-0 space-y-4",
          isMobile && "min-h-0 flex-auto overflow-y-auto px-4 py-4",
        )}
      >
        {/* Current → target: the shape on the right is the drop zone and becomes the new image. */}
        <div className="flex items-start justify-center gap-5">
          <div className={columnClassName}>
            <div
              className={cn(role === "cover" && "w-full", isReady && "opacity-60")}
              data-testid="entity-image-current"
            >
              {renderCurrent(imageClassName)}
            </div>
            <Badge
              variant={hasCustom ? "default" : "secondary"}
              className="text-2xs h-5 px-1.5"
              title={
                existing.ref
                  ? t("image.updated_at", {
                      date: formatDate(existing.ref.updatedAt, dateFormatting),
                    })
                  : undefined
              }
            >
              {hasCustom ? t("image.badge_custom") : t("image.badge_default")}
            </Badge>
          </div>

          <Icons.ArrowRight
            className={cn(
              "text-muted-foreground size-4 shrink-0 rtl:rotate-180",
              role === "logo" ? "mt-8" : "mt-4 sm:mt-6",
            )}
          />

          <div className={columnClassName}>
            <EntityImageDropzone
              onFile={handleFile}
              shape={role}
              disabled={state.status === "processing" || isBusy}
            >
              {isReady && renderCandidate(state.candidate.dataUri, imageClassName)}
            </EntityImageDropzone>
            <span
              className={cn(
                "text-2xs flex h-5 items-center font-medium uppercase tracking-wide",
                isReady ? "text-primary" : "text-muted-foreground",
              )}
            >
              {t(`image.preview_new_${role}`)}
            </span>
          </div>
        </div>

        {/* Help line for the target above. */}
        <div
          className="bg-muted/40 text-muted-foreground flex min-h-10 flex-wrap items-center justify-center gap-x-3 gap-y-1 rounded-lg px-3 py-2 text-center text-xs"
          data-testid="entity-image-help"
        >
          {state.status === "processing" ? (
            <>
              <Spinner className="size-3.5" />
              {t("image.processing")}
            </>
          ) : isReady ? (
            <>
              <span>
                {t("image.preview_meta", {
                  width: state.candidate.width,
                  height: state.candidate.height,
                  size: formatBytes(state.candidate.blob.size, numbers),
                  original: formatBytes(state.originalBytes, numbers),
                })}
              </span>
              <Button
                type="button"
                variant="link"
                size="sm"
                className="h-auto p-0 text-xs"
                disabled={isBusy}
                onClick={() => setState({ status: "idle" })}
              >
                {t("image.choose_different")}
              </Button>
            </>
          ) : (
            <span>
              <span className="text-foreground font-medium">{t("image.dropzone_cta")}</span>{" "}
              {t("image.dropzone_or_drop")}
              <br />
              {t(`image.dropzone_hint_${role}`)}
            </span>
          )}
        </div>

        {state.status === "error" && (
          <Alert variant="destructive" data-testid="entity-image-error">
            <Icons.AlertCircle className="size-4" />
            <AlertDescription>{t(errorKey(state.code))}</AlertDescription>
          </Alert>
        )}

        {renderPreview?.(isReady ? state.candidate.dataUri : undefined)}
      </div>

      <DialogFooter className={cn(isMobile ? "border-t px-4 py-4 pb-4" : "gap-2")}>
        {/* Mobile: full-width stack, primary on top (DialogFooter reverses column order). */}
        {hasCustom && (
          <Button
            type="button"
            variant="ghost"
            className={cn(isMobile ? "w-full" : "sm:me-auto")}
            disabled={isBusy}
            aria-busy={resetImage.isPending}
            onClick={handleReset}
            data-testid="entity-image-reset"
          >
            {resetImage.isPending ? (
              <Spinner className="size-4" />
            ) : (
              <Icons.RotateCcw className="size-4" />
            )}
            {t("image.reset")}
          </Button>
        )}
        <div className={cn("flex gap-2", isMobile && "w-full flex-col-reverse")}>
          <Button
            type="button"
            variant="outline"
            className={cn(isMobile && "w-full")}
            disabled={isBusy}
            onClick={onClose}
          >
            {t("common:cancel")}
          </Button>
          <Button
            type="button"
            className={cn(isMobile && "w-full")}
            disabled={!isReady || isBusy}
            aria-busy={setImage.isPending}
            onClick={handleSave}
            data-testid="entity-image-save"
          >
            {setImage.isPending && <Spinner className="size-4" />}
            {t(`image.save_${role}`)}
          </Button>
        </div>
      </DialogFooter>
    </>
  );
}
