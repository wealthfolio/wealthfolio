import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { AnimatePresence, motion } from "motion/react";
import { useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Spinner, formRowClassName, useNumberFormatting } from "@wealthfolio/ui";
import { cn } from "@/lib/utils";
import { matchesAccept, useFilePickerAccept } from "@/lib/file-accept";

interface FileDropzoneProps {
  file: File | null;
  onFileChange: (file: File | null) => void;
  isLoading?: boolean;
  accept: string;
  /** The accepted formats, as shown under the drop target and when a pick is refused. */
  formatHint?: string;
  isValid?: boolean;
  error?: string | null;
  /**
   * "row" draws a phone form row for a FormRowGroup: the file's name and size,
   * with Change, or a row that opens the file picker.
   */
  variant?: "dropzone" | "row";
  /** Shown before the size in the row variant, such as the file's row count. */
  detail?: ReactNode;
}

export const FileDropzone = ({
  file,
  onFileChange,
  isLoading = false,
  accept,
  formatHint: formatHintProp,
  isValid = true,
  error = null,
  variant = "dropzone",
  detail,
}: FileDropzoneProps) => {
  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const [isDragging, setIsDragging] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const pickerAccept = useFilePickerAccept(accept);
  const formatHint = formatHintProp ?? t("activity:import.upload.csvOrExcel");

  const handleDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragging(true);
  };

  const handleDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragging(false);
  };

  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragging(false);

    if (e.dataTransfer.files && e.dataTransfer.files.length > 0) {
      onFileChange(e.dataTransfer.files[0]);
    }
  };

  const handleFileInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const pickedFile = e.target.files?.[0];
    if (!pickedFile) return;

    // A picker shown without its filter lets any file through.
    if (pickerAccept === undefined && !matchesAccept(pickedFile, accept)) {
      e.target.value = "";
      toast.error(formatHint);
      return;
    }

    onFileChange(pickedFile);
  };

  const handleClick = () => {
    if (!file && !isLoading) {
      fileInputRef.current?.click();
    }
  };

  const handleRemoveFile = (e: React.MouseEvent) => {
    e.stopPropagation(); // Prevent triggering the parent div's click handler
    onFileChange(null);
    if (fileInputRef.current) {
      fileInputRef.current.value = "";
    }
  };

  const sizeLabel = file
    ? `${numbers.formatDecimal(file.size / 1024, {
        minimumFractionDigits: 2,
        maximumFractionDigits: 2,
      })} KB`
    : "";

  if (variant === "row") {
    const hasError = !!file && (!isValid || !!error);
    const fileInput = (
      <input
        type="file"
        ref={fileInputRef}
        onChange={handleFileInputChange}
        className="hidden"
        accept={pickerAccept}
        disabled={isLoading}
      />
    );
    const tile = (
      <span
        aria-hidden="true"
        className={cn(
          "flex size-8 shrink-0 items-center justify-center rounded-lg",
          isLoading
            ? "bg-info-subtle"
            : hasError
              ? "bg-destructive-subtle"
              : file
                ? "bg-success-subtle"
                : "bg-muted",
        )}
      >
        {isLoading ? (
          <Spinner className="text-info h-4 w-4" />
        ) : hasError ? (
          <Icons.AlertCircle className="text-destructive h-4 w-4" />
        ) : file ? (
          <Icons.Check className="text-success h-4 w-4" />
        ) : (
          <Icons.Import className="text-muted-foreground h-4 w-4" />
        )}
      </span>
    );

    return (
      <div onDragOver={handleDragOver} onDragLeave={handleDragLeave} onDrop={handleDrop}>
        {fileInput}
        {file || isLoading ? (
          <div className="flex min-h-14 items-center gap-3 py-2 ps-4 pe-2">
            {tile}
            <div className="min-w-0 flex-1">
              <p className={cn("truncate text-base", hasError && "text-destructive")} dir="auto">
                {isLoading ? t("activity:import.upload.processingFile") : file?.name}
              </p>
              {file && !isLoading && (
                <p className="text-muted-foreground truncate text-sm">
                  {detail ? (
                    <>
                      {detail} · {sizeLabel}
                    </>
                  ) : (
                    sizeLabel
                  )}
                </p>
              )}
            </div>
            {file && !isLoading && (
              <Button
                type="button"
                variant="ghost"
                className="text-primary min-h-11 shrink-0 px-3"
                onClick={() => {
                  const input = fileInputRef.current;
                  if (!input) return;
                  // Without this, picking the same file again (fixed since) fires no change
                  input.value = "";
                  input.click();
                }}
              >
                {t("activity:import.phone.upload.changeFile")}
              </Button>
            )}
          </div>
        ) : (
          <button
            type="button"
            className={cn(formRowClassName, isDragging && "bg-primary/5")}
            onClick={handleClick}
          >
            {tile}
            <span className="min-w-0 flex-1">
              <span className="block truncate">{t("activity:import.phone.upload.chooseFile")}</span>
              <span className="text-muted-foreground block truncate text-sm">{formatHint}</span>
            </span>
            <Icons.ChevronRight
              className="h-4 w-4 shrink-0 opacity-50 rtl:rotate-180"
              aria-hidden="true"
            />
          </button>
        )}
      </div>
    );
  }

  // Determine the border and background colors based on state
  // Use same styling as AccountSelector - icons show status colors, not background
  const getBorderClasses = () => {
    if (isDragging) {
      return "border-primary bg-primary/5";
    }

    if (file && isValid && !error && !isLoading) {
      return "border-border bg-background";
    }

    return "border-border bg-background/50 hover:bg-background/80 hover:border-muted-foreground/50";
  };

  // Animation variants for icon containers
  const iconContainerVariants = {
    initial: {
      scale: 0.8,
      opacity: 0,
      rotate: -10,
    },
    animate: {
      scale: 1,
      opacity: 1,
      rotate: 0,
      transition: {
        type: "spring",
        stiffness: 260,
        damping: 20,
        duration: 0.5,
      },
    },
    exit: {
      scale: 0.8,
      opacity: 0,
      rotate: 10,
      transition: { duration: 0.3 },
    },
  } as const;

  // Animation variants for icons
  const iconVariants = {
    initial: { scale: 0.6, opacity: 0 },
    animate: {
      scale: 1,
      opacity: 1,
      transition: {
        delay: 0.1,
        type: "spring",
        stiffness: 300,
      },
    },
  } as const;

  // Use solid border when file is valid
  const useSolidBorder = file && isValid && !error && !isLoading;

  return (
    <div
      className={`group relative flex h-full flex-col justify-center rounded-lg border p-4 transition-colors ${useSolidBorder ? "" : "border-dashed"} ${getBorderClasses()} ${!file && !isLoading ? "cursor-pointer" : ""}`}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      onClick={handleClick}
    >
      <input
        type="file"
        ref={fileInputRef}
        onChange={handleFileInputChange}
        className="hidden"
        accept={pickerAccept}
        disabled={isLoading}
      />

      {file && !isLoading && (
        <div
          className="bg-background/90 dark:bg-background/95 pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-lg opacity-0 transition-opacity duration-200 group-hover:pointer-events-auto group-hover:opacity-90 pointer-coarse:pointer-events-auto pointer-coarse:static pointer-coarse:order-last pointer-coarse:mt-3 pointer-coarse:bg-transparent pointer-coarse:opacity-100"
          onClick={(e) => e.stopPropagation()}
        >
          <div className="flex flex-col items-center gap-3">
            <Button size="sm" onClick={handleRemoveFile} className="flex items-center gap-1.5 px-3">
              <Icons.Trash className="h-4 w-4" />
              <span>{t("activity:import.upload.removeFile")}</span>
            </Button>
          </div>
        </div>
      )}

      <div className="flex flex-col items-center justify-center space-y-2">
        <AnimatePresence mode="wait">
          {isLoading ? (
            <motion.div
              key="loading"
              variants={iconContainerVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              className="bg-info-subtle flex h-10 w-10 items-center justify-center rounded-full shadow-sm"
            >
              <motion.div variants={iconVariants} initial="initial" animate="animate">
                <Spinner className="text-info h-5 w-5" />
              </motion.div>
            </motion.div>
          ) : file && (!isValid || error) ? (
            <motion.div
              key="error"
              variants={iconContainerVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              className="bg-destructive-subtle flex h-10 w-10 items-center justify-center rounded-full shadow-sm"
            >
              <motion.div variants={iconVariants} initial="initial" animate="animate">
                <Icons.AlertCircle className="text-destructive h-5 w-5" />
              </motion.div>
            </motion.div>
          ) : file ? (
            <motion.div
              key="file"
              variants={iconContainerVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              className="bg-success-subtle flex h-10 w-10 items-center justify-center rounded-full shadow-sm"
            >
              <motion.div variants={iconVariants} initial="initial" animate="animate">
                {isValid ? (
                  <Icons.CheckCircle className="text-success h-5 w-5" />
                ) : (
                  <Icons.FileText className="text-success h-5 w-5" />
                )}
              </motion.div>
            </motion.div>
          ) : (
            <motion.div
              key="upload"
              variants={iconContainerVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              className="bg-muted flex h-10 w-10 items-center justify-center rounded-full shadow-sm"
            >
              <motion.div variants={iconVariants} initial="initial" animate="animate">
                <Icons.Import className="text-muted-foreground h-5 w-5" />
              </motion.div>
            </motion.div>
          )}
        </AnimatePresence>

        <div className="space-y-0.5 text-center">
          <AnimatePresence mode="wait">
            {isLoading ? (
              <motion.p
                key="loading-text"
                initial={{ opacity: 0, y: 5 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -5 }}
                transition={{ duration: 0.2 }}
                className="text-xs font-medium"
              >
                {t("activity:import.upload.processingFile")}
              </motion.p>
            ) : file && (!isValid || error) ? (
              <motion.div
                key="error-info"
                initial={{ opacity: 0, y: 5 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -5 }}
                transition={{ duration: 0.2 }}
                className="space-y-0"
              >
                <p className="text-destructive font-medium">{file.name}</p>
                <p className="text-destructive text-xs">
                  {numbers.formatDecimal(file.size / 1024, {
                    minimumFractionDigits: 2,
                    maximumFractionDigits: 2,
                  })}{" "}
                  KB
                </p>
              </motion.div>
            ) : file ? (
              <motion.div
                key="file-info"
                initial={{ opacity: 0, y: 5 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -5 }}
                transition={{ duration: 0.2 }}
                className="space-y-0"
              >
                <p className="text-xs font-medium">{file.name}</p>
                <p className="text-muted-foreground text-xs">
                  {numbers.formatDecimal(file.size / 1024, {
                    minimumFractionDigits: 2,
                    maximumFractionDigits: 2,
                  })}{" "}
                  KB
                </p>
              </motion.div>
            ) : (
              <motion.div
                key="upload-text"
                initial={{ opacity: 0, y: 5 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -5 }}
                transition={{ duration: 0.2 }}
              >
                <p className="text-xs font-medium">
                  <span className="text-primary">{t("activity:import.upload.clickToUpload")}</span>{" "}
                  {t("activity:import.upload.orDrop")}
                </p>
                <p className="text-muted-foreground text-xs">{formatHint}</p>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>
    </div>
  );
};
