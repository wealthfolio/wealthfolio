import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { LOGO_ACCEPT } from "@/lib/normalize-entity-image";
import { cn } from "@/lib/utils";

interface EntityImageDropzoneProps {
  onFile: (file: File) => void;
  disabled?: boolean;
  /** `logo` is a circle like an avatar; `cover` a wide rectangle like a goal card. */
  shape?: "logo" | "cover";
  /** Rendered inside the target once an image is chosen (the candidate). */
  children?: ReactNode;
  className?: string;
}

/** File picker + HTML5 drop target, shaped like the image it will replace. */
export function EntityImageDropzone({
  onFile,
  disabled = false,
  shape = "logo",
  children,
  className,
}: EntityImageDropzoneProps) {
  const { t } = useTranslation("common");
  const rounded = shape === "logo" ? "rounded-full" : "rounded-lg";
  const [isDragging, setIsDragging] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const hasImage = !!children;

  const openPicker = () => {
    if (!disabled) inputRef.current?.click();
  };

  const handleDrop = (event: React.DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.stopPropagation();
    setIsDragging(false);
    if (disabled) return;
    const file = event.dataTransfer.files?.[0];
    if (file) onFile(file);
  };

  const handleInputChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file) onFile(file);
    // Allow re-selecting the same file after an error or "choose a different image".
    event.target.value = "";
  };

  return (
    <div
      role="button"
      tabIndex={disabled ? -1 : 0}
      aria-disabled={disabled}
      aria-label={t("image.dropzone_cta")}
      data-testid="entity-image-dropzone"
      onClick={openPicker}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          openPicker();
        }
      }}
      onDragOver={(event) => {
        event.preventDefault();
        event.stopPropagation();
        if (!disabled) setIsDragging(true);
      }}
      onDragLeave={(event) => {
        event.preventDefault();
        event.stopPropagation();
        setIsDragging(false);
      }}
      onDrop={handleDrop}
      className={cn(
        "focus-visible:ring-ring group relative flex shrink-0 items-center justify-center overflow-hidden transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-offset-2",
        rounded,
        shape === "logo" ? "size-20" : "h-[46px] w-28 sm:h-[66px] sm:w-40",
        hasImage
          ? "ring-primary ring-offset-background ring-2 ring-offset-2"
          : "border-2 border-dotted",
        !hasImage &&
          (isDragging
            ? "border-primary bg-primary/10 text-primary scale-105"
            : "border-muted-foreground/40 text-muted-foreground hover:border-muted-foreground hover:bg-muted/60"),
        hasImage && isDragging && "scale-105",
        disabled ? "cursor-default opacity-60" : "cursor-pointer",
        className,
      )}
    >
      <input
        ref={inputRef}
        type="file"
        accept={LOGO_ACCEPT}
        className="hidden"
        disabled={disabled}
        data-testid="entity-image-file-input"
        onChange={handleInputChange}
      />
      {hasImage ? (
        <>
          {children}
          {/* Hover affordance: the circle stays the way to swap the image. */}
          <span
            aria-hidden
            className={cn(
              "absolute inset-0 flex items-center justify-center bg-black/45 text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100",
              rounded,
            )}
          >
            <Icons.ImageUp className="size-5" />
          </span>
        </>
      ) : (
        <Icons.ImageUp className="size-7" />
      )}
    </div>
  );
}
