/**
 * Whether a popup belongs to the screen on top, or to no screen. A screen kept out of
 * sight keeps its open popups, hidden with it.
 */
export function isPopupOfShownScreen(popup: Element, topScreenId: string | undefined) {
  const scope = popup.closest("[data-portal-scope]")?.getAttribute("data-portal-scope");
  return scope === undefined || scope === topScreenId;
}
