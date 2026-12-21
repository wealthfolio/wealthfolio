import { describe, expect, it } from "vitest";
import { accountRanks, mergeAccountOrder, moveItem } from "./account-order";

describe("accountRanks", () => {
  it("places accounts the order does not list last", () => {
    const rank = accountRanks(["b", "a"]);
    expect([rank("b"), rank("a"), rank("new")]).toEqual([0, 1, 2]);
  });
});

describe("moveItem", () => {
  it("moves an item and stops at the ends", () => {
    expect(moveItem(["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
    expect(moveItem(["a", "b"], 0, -1)).toEqual(["a", "b"]);
    expect(moveItem(["a", "b"], 1, 2)).toEqual(["a", "b"]);
  });
});

describe("mergeAccountOrder", () => {
  it("keeps the place of accounts that were not reordered", () => {
    expect(mergeAccountOrder(["a", "hidden", "c"], ["c", "a"])).toEqual(["c", "hidden", "a"]);
  });

  it("adds accounts the saved order does not list", () => {
    expect(mergeAccountOrder([], ["b", "a"])).toEqual(["b", "a"]);
    expect(mergeAccountOrder(["a", "hidden"], ["new", "a"])).toEqual(["new", "hidden", "a"]);
  });
});
