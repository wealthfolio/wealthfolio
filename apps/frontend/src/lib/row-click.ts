import type { MouseEvent } from "react";

/**
 * Parts of a clickable table row that keep their own click behaviour. A cell
 * can opt out whole with `data-row-click-ignore`, so a near miss beside a small
 * control (a checkbox, a row menu) does not trigger the row.
 */
const ROW_CLICK_IGNORED =
  // Checkboxes and switches are drawn as a `span` beside their hidden input.
  "button, a, input, label, [role=checkbox], [role=switch], [data-row-click-ignore]";

/** True when a click on a table row landed on the row itself, not one of its controls. */
export function isRowBodyClick(event: MouseEvent<HTMLElement>): boolean {
  const target = event.target as Element;
  // Popovers and menus opened from the row render outside it but still bubble
  // here through React; only clicks inside the row itself count.
  if (!event.currentTarget.contains(target) || target.closest(ROW_CLICK_IGNORED)) return false;
  // Dragging across the row's text to select it (web build) is not a click.
  // Text highlighted elsewhere does not count: a row whose text cannot be
  // selected leaves that highlight in place when clicked.
  const selection = window.getSelection();
  return !selection || selection.isCollapsed || !event.currentTarget.contains(selection.focusNode);
}
