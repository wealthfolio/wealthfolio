// @vitest-environment jsdom
import { renderHook } from "@testing-library/react";
import { expect, it } from "vitest";

import { useColumnOrder } from "./use-column-order";

// The grid re-measures and renders again on a new order, so one per render never ends.
it("keeps the same order when the columns are rebuilt with the same ids", () => {
  const { result, rerender } = renderHook(() =>
    useColumnOrder([{ id: "date" }, { id: "price" }], "test-column-order"),
  );
  const first = result.current.columnOrder;
  rerender();
  expect(result.current.columnOrder).toBe(first);
});
