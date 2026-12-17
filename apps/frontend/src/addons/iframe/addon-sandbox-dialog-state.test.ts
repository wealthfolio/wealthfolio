// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { observeSandboxDialogState } from "./addon-sandbox-dialog-state";

function addBackdrop(slot: string, attributes: Record<string, string> = {}) {
  const element = document.createElement("div");
  element.setAttribute("data-slot", slot);
  for (const [name, value] of Object.entries(attributes)) {
    element.setAttribute(name, value);
  }
  document.body.appendChild(element);
  return element;
}

// MutationObserver callbacks run as microtasks.
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("observeSandboxDialogState", () => {
  afterEach(() => {
    document.body.replaceChildren();
  });

  it.each(["dialog-overlay", "alert-dialog-overlay", "sheet-overlay"])(
    "reports a %s backdrop opening and closing",
    async (slot) => {
      const onChange = vi.fn();
      const stop = observeSandboxDialogState(document, onChange);

      const backdrop = addBackdrop(slot, { "data-open": "" });
      await flush();
      expect(onChange).toHaveBeenLastCalledWith(true);

      // Base UI marks the backdrop closed while it fades out, then removes it.
      backdrop.removeAttribute("data-open");
      backdrop.setAttribute("data-closed", "");
      await flush();
      expect(onChange).toHaveBeenLastCalledWith(false);

      backdrop.remove();
      await flush();
      expect(onChange).toHaveBeenCalledTimes(2);
      stop();
    },
  );

  it("follows a Radix backdrop through its data-state", async () => {
    const onChange = vi.fn();
    const stop = observeSandboxDialogState(document, onChange);

    const backdrop = addBackdrop("dialog-overlay", { "data-state": "open" });
    await flush();
    expect(onChange).toHaveBeenLastCalledWith(true);

    backdrop.setAttribute("data-state", "closed");
    await flush();
    expect(onChange).toHaveBeenLastCalledWith(false);
    stop();
  });

  it("reports only changes, staying open while a second dialog stacks", async () => {
    const onChange = vi.fn();
    const stop = observeSandboxDialogState(document, onChange);

    const first = addBackdrop("dialog-overlay", { "data-open": "" });
    await flush();
    const second = addBackdrop("alert-dialog-overlay", { "data-open": "" });
    await flush();
    second.remove();
    await flush();
    expect(onChange.mock.calls).toEqual([[true]]);

    first.remove();
    await flush();
    expect(onChange.mock.calls).toEqual([[true], [false]]);
    stop();
  });

  it("ignores popups without a modal backdrop", async () => {
    const onChange = vi.fn();
    const stop = observeSandboxDialogState(document, onChange);

    addBackdrop("popover-content", { "data-open": "" });
    addBackdrop("dialog-content", { "data-open": "" });
    await flush();

    expect(onChange).not.toHaveBeenCalled();
    stop();
  });

  it("reports a backdrop already open when observing starts, and nothing after stopping", async () => {
    addBackdrop("dialog-overlay", { "data-open": "" });
    const onChange = vi.fn();
    const stop = observeSandboxDialogState(document, onChange);
    expect(onChange).toHaveBeenCalledWith(true);

    stop();
    document.body.replaceChildren();
    await flush();
    expect(onChange).toHaveBeenCalledTimes(1);
  });
});
