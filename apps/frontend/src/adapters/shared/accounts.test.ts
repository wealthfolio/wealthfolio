import { beforeEach, expect, it, vi } from "vitest";
import { getAccounts } from "./accounts";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), logger: { error: vi.fn() } }));
vi.mock("./platform", () => ({ invoke: mocks.invoke, logger: mocks.logger, isTauri: true }));
beforeEach(() => mocks.invoke.mockReset().mockResolvedValue([]));

it.each([
  ["omits archived accounts by default", [], false],
  ["omits archived accounts for false", [false], false],
  ["includes archived accounts for true", [true], true],
] as [string, [boolean?], boolean][])("%s", async (_name, args, includeArchived) => {
  await getAccounts(...args);
  expect(mocks.invoke).toHaveBeenCalledExactlyOnceWith("get_accounts", { includeArchived });
});
