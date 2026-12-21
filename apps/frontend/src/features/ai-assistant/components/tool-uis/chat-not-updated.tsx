import { Button } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";

interface ChatNotUpdatedProps {
  /** Defaults to a generic "saved, but this chat couldn't be updated". */
  message?: string;
  onRetry: () => void;
  isRetrying: boolean;
}

/** A save that worked but couldn't be marked in the chat, with a retry of the mark alone. */
export function ChatNotUpdated({ message, onRetry, isRetrying }: ChatNotUpdatedProps) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
      <p className="text-destructive text-xs">{message ?? t("ai:toolResultMark.chatNotUpdated")}</p>
      <Button
        variant="link"
        size="sm"
        className="h-auto p-0 text-xs"
        onClick={onRetry}
        disabled={isRetrying}
      >
        {t("ai:toolResultMark.retry")}
      </Button>
    </div>
  );
}
