// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { installRemoteModeCsp } from "./remote-csp";

describe("installRemoteModeCsp", () => {
  it("installs a meta CSP narrowing connect-src to the server origin", () => {
    installRemoteModeCsp("https://wealth.example.com");
    const meta = document.head.querySelector("meta[data-remote-mode-csp]");
    expect(meta?.getAttribute("http-equiv")).toBe("Content-Security-Policy");
    const content = meta?.getAttribute("content") ?? "";
    expect(content).toBe(
      "connect-src 'self' ipc: http://ipc.localhost https://wealthfolio.app https://auth.wealthfolio.app https://connect.wealthfolio.app https://connect-staging.wealthfolio.app https://wealth.example.com",
    );
    // No bare-scheme wildcards: the whole point is to undo the static
    // `http:` / `https:` widening in the Remote Mode build.
    const sources = content.replace("connect-src ", "").split(" ");
    expect(sources).not.toContain("http:");
    expect(sources).not.toContain("https:");
  });

  it("replaces a previous install instead of stacking policies", () => {
    installRemoteModeCsp("https://one.example.com");
    installRemoteModeCsp("https://two.example.com");
    const metas = document.head.querySelectorAll("meta[data-remote-mode-csp]");
    expect(metas).toHaveLength(1);
    expect(metas[0]?.getAttribute("content")).toContain("https://two.example.com");
    expect(metas[0]?.getAttribute("content")).not.toContain("one.example.com");
  });
});
