// Backdrops of the modal overlays in @wealthfolio/ui (Base UI marks a closing
// one `data-closed`). `data-state="closed"` covers add-ons that bundle their
// own shadcn/Radix dialogs under the same slot names.
const OPEN_BACKDROP_SELECTOR = ["dialog-overlay", "alert-dialog-overlay", "sheet-overlay"]
  .map((slot) => `[data-slot="${slot}"]:not([data-closed]):not([data-state="closed"])`)
  .join(", ");

/**
 * Watches the sandbox document for an open modal backdrop and reports each
 * change as a bare flag. A backdrop dims only the add-on frame; the host uses
 * the flag to dim the rest of the window to match.
 */
export function observeSandboxDialogState(
  target: Document,
  onChange: (open: boolean) => void,
): () => void {
  let open = false;
  const update = () => {
    const next = target.querySelector(OPEN_BACKDROP_SELECTOR) !== null;
    if (next === open) {
      return;
    }
    open = next;
    onChange(open);
  };
  const observer = new MutationObserver(update);
  observer.observe(target.body, {
    attributeFilter: ["data-closed", "data-open", "data-slot", "data-state"],
    attributes: true,
    childList: true,
    subtree: true,
  });
  update();
  return () => observer.disconnect();
}
