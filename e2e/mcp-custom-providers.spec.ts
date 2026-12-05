import { expect, test } from "./fixtures";
import { api, uniqueName } from "./api";
import { BASE_URL, completeOnboardingIfNeeded, gotoAppPath } from "./helpers";

for (const direction of ["ltr", "rtl"] as const) {
  test(`create a disabled feed through MCP and save its key in Wealthfolio (${direction})`, async ({
    page,
  }) => {
    await completeOnboardingIfNeeded(page);
    if (direction === "rtl") await page.setViewportSize({ width: 390, height: 844 });
    const name = uniqueName(`MCP feed ${direction}`);
    const code = name.toLowerCase().replaceAll(" ", "-");
    const token = await api<{ id: string; token: string }>(page, "POST", "/agent-access/tokens", {
      name,
      scopes: ["market-data:configure"],
    });
    const source = {
      kind: "latest",
      format: "json",
      url: "https://example.com/prices/{SYMBOL}",
      pricePath: "$.price",
    };
    const call = async (tool: string, args: object) => {
      const response = await page.request.post(`${BASE_URL}/mcp`, {
        headers: {
          Authorization: `Bearer ${token.token}`,
          Accept: "application/json, text/event-stream",
          "MCP-Protocol-Version": "2026-07-28",
          "Mcp-Method": "tools/call",
          "Mcp-Name": tool,
        },
        data: {
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: {
            name: tool,
            arguments: args,
            _meta: {
              "io.modelcontextprotocol/protocolVersion": "2026-07-28",
              "io.modelcontextprotocol/clientCapabilities": {},
              "io.modelcontextprotocol/clientInfo": { name: "e2e", version: "1" },
            },
          },
        },
      });
      expect(response.status()).toBe(200);
      const text = await response.text();
      const message = text.split("\n").find((line) => line.startsWith("data: "));
      return JSON.parse(message?.slice(6) ?? text).result;
    };

    let credentialId: string | undefined;
    try {
      const publicFeed = await call("create_custom_provider", {
        code: `${code}-public`,
        name: `${name} public`,
        sources: [source],
      });
      expect(publicFeed.structuredContent).toEqual({
        providerId: `CUSTOM:${code}-public`,
        enabled: true,
        needsCredentials: false,
      });
      const edited = await call("update_custom_provider", {
        providerId: `CUSTOM:${code}-public`,
        sources: [{ ...source, pricePath: "$.close" }],
      });
      expect(edited.structuredContent?.providerId).toBe(`CUSTOM:${code}-public`);
      const rejected = await call("test_custom_provider_source", {
        source: { ...source, url: "https://localhost/quotes" },
        symbol: "TEST",
      });
      expect(rejected.isError).toBe(true);

      const draft = await call("create_custom_provider", {
        code,
        name,
        sources: [{ ...source, credentialHeader: "Authorization" }],
      });
      expect(draft.structuredContent).toEqual({
        providerId: `CUSTOM:${code}`,
        enabled: false,
        needsCredentials: true,
      });

      await gotoAppPath(page, `/settings/market-data?dir=${direction}`);
      const row = page.getByRole("listitem").filter({ has: page.getByText(name, { exact: true }) });
      await row.getByRole("button", { name: "Edit custom provider", exact: true }).click();
      const dialog = page.getByRole("dialog");
      const credentialField = dialog.getByLabel("Value for authorization", { exact: true });
      await credentialField.fill("Bearer fixture-key");
      const request = page.waitForRequest(
        (value) => value.method() === "POST" && value.url().endsWith("/api/v1/secrets"),
      );
      if (direction === "ltr") {
        await credentialField.press("Enter");
      } else {
        await credentialField
          .locator("..")
          .getByRole("button", { name: "Save", exact: true })
          .click();
      }
      credentialId = (await request).postDataJSON().secretKey;
      expect(credentialId).toMatch(/^custom-provider-key:/);
      await expect(dialog.getByRole("status")).toHaveText("API key saved");
      await expect(credentialField).toHaveValue("");

      const providers = await api<
        { id: string; enabled: boolean; sources: { headers: string; pricePath: string }[] }[]
      >(page, "GET", "/custom-providers");
      expect(
        providers.find((provider) => provider.id === `${code}-public`)?.sources[0].pricePath,
      ).toBe("$.close");
      const provider = providers.find((provider) => provider.id === code);
      expect(provider?.enabled).toBe(false);
      expect(provider?.sources[0].headers).toContain(`__SECRET__${credentialId}`);
      expect(provider?.sources[0].headers).not.toContain("fixture-key");
    } finally {
      if (credentialId) {
        await page.request.delete(`${BASE_URL}/api/v1/secrets`, {
          params: { secretKey: credentialId },
        });
      }
      await page.request.delete(`${BASE_URL}/api/v1/custom-providers/${code}`);
      await page.request.delete(`${BASE_URL}/api/v1/custom-providers/${code}-public`);
      await page.request.delete(`${BASE_URL}/api/v1/agent-access/tokens/${token.id}`);
    }
  });
}
