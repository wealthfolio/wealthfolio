import { describe, expect, it } from "vitest";
import { activityTexts } from "./activity-utils";

describe("activityTexts", () => {
  it("shows a note equal to the description once", () => {
    expect(activityTexts("CARD TESCO 3021", "CARD TESCO 3021")).toEqual({
      description: "CARD TESCO 3021",
      note: undefined,
    });
    expect(activityTexts("CARD TESCO 3021", " CARD TESCO 3021 ").note).toBeUndefined();
  });

  it("shows the note when the user changed it", () => {
    expect(activityTexts("CARD TESCO 3021", "Weekly shop")).toEqual({
      description: "CARD TESCO 3021",
      note: "Weekly shop",
    });
  });

  it("shows the note alone when there is no description", () => {
    expect(activityTexts(null, "My note")).toEqual({ description: undefined, note: "My note" });
    expect(activityTexts(undefined, "  ")).toEqual({ description: undefined, note: undefined });
  });
});
