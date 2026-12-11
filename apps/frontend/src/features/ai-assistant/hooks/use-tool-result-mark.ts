import { updateToolResult } from "@/adapters";
import { useAuiState } from "@assistant-ui/react";
import { useCallback, useState } from "react";
import { useRuntimeContext } from "./use-runtime-context";

type ResultPatch = Record<string, unknown>;

/**
 * Marks a confirm card's tool result once its draft is saved, so a reopened
 * chat shows the card as done.
 *
 * A failed mark keeps its patch: `retryMark` sends that patch again and never
 * repeats the save. `isStreaming` is true while the card's message is still
 * streaming; the chat stores the message only when it finishes, so a save
 * before then has nothing to mark.
 */
export function useToolResultMark(
  toolCallId: string | undefined,
  send: typeof updateToolResult = updateToolResult,
) {
  const threadId = useRuntimeContext().currentThreadId;
  const isStreaming = useAuiState((s) => s.optional.message?.status?.type === "running");
  const [failedPatch, setFailedPatch] = useState<ResultPatch | null>(null);
  const [isRetrying, setIsRetrying] = useState(false);

  const mark = useCallback(
    async (resultPatch: ResultPatch): Promise<boolean> => {
      try {
        if (!threadId || !toolCallId) throw new Error("No chat to update");
        await send({ threadId, toolCallId, resultPatch });
        // Cleared only now, so a retry keeps its notice and focused button.
        setFailedPatch(null);
        return true;
      } catch (error) {
        console.error("Failed to update the tool result:", error);
        setFailedPatch(resultPatch);
        return false;
      }
    },
    [threadId, toolCallId, send],
  );

  const retryMark = useCallback(async () => {
    if (!failedPatch || isRetrying) return;
    setIsRetrying(true);
    try {
      await mark(failedPatch);
    } finally {
      setIsRetrying(false);
    }
  }, [failedPatch, isRetrying, mark]);

  return { mark, retryMark, markFailed: failedPatch !== null, isRetrying, isStreaming };
}
