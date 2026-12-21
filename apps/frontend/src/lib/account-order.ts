/** Each account's place in the user's order; one it does not list comes last. */
export function accountRanks(order: readonly string[]): (accountId: string) => number {
  const ranks = new Map(order.map((id, index) => [id, index]));
  return (accountId) => ranks.get(accountId) ?? order.length;
}

/** The list with the item at `from` moved to `to`. */
export function moveItem<T>(items: readonly T[], from: number, to: number): T[] {
  if (to < 0 || to >= items.length) return [...items];
  const next = [...items];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}

/**
 * The saved order with the accounts in `reordered` put in their new order. The
 * others, such as hidden accounts, keep their places.
 */
export function mergeAccountOrder(saved: readonly string[], reordered: readonly string[]) {
  const moved = new Set(reordered);
  const next = [...reordered];
  const merged = saved.map((id) => (moved.has(id) ? next.shift()! : id));
  return [...merged, ...next];
}
