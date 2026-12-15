import { fireEvent, render, screen } from "@/test/render";
import i18n from "i18next";
import { describe, expect, it, vi } from "vitest";

import { FileDropzone } from "./file-dropzone";

vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isTauri: false, isAndroid: false }),
}));

describe("FileDropzone row", () => {
  it("clears the picker before Change opens it, so the same file can be picked again", () => {
    const file = new File(["date,amount\n"], "statement.csv", { type: "text/csv" });
    const { container } = render(
      <FileDropzone file={file} onFileChange={vi.fn()} accept=".csv" variant="row" />,
    );
    const input = container.querySelector<HTMLInputElement>("input[type=file]");
    if (!input) throw new Error("no file input");
    // jsdom can't hold a picked file's path, so the input stands in for one
    const calls: string[] = [];
    Object.defineProperty(input, "value", {
      configurable: true,
      get: () => "C:\\fakepath\\statement.csv",
      set: (value: string) => calls.push(`value=${value}`),
    });
    input.click = () => calls.push("click");

    fireEvent.click(
      screen.getByRole("button", { name: i18n.t("activity:import.phone.upload.changeFile") }),
    );

    expect(calls).toEqual(["value=", "click"]);
  });
});
