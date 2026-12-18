---
name: mcp-agent-access
description: >
  Connect external AI agents to Wealthfolio’s portfolio MCP server (Streamable
  HTTP). Use when enabling AI agent access, minting scoped tokens, configuring
  Claude Code / Codex / Cursor MCP clients, or explaining
  crates/wealthfolio-mcp. There is no standalone `wealthfolio mcp serve` stdio
  binary today.
---

# Wealthfolio MCP agent access

Wealthfolio exposes portfolio tools over the Model Context Protocol as
**Streamable HTTP**, reusing the same typed catalog as the in-app assistant
(`crates/agent-tools`, served by `crates/wealthfolio-mcp`).

## What ships (and what does not)

| Shipped                                                       | Not shipped                                                          |
| ------------------------------------------------------------- | -------------------------------------------------------------------- |
| Desktop embedded MCP at `http://127.0.0.1:<port>/mcp`         | CLI stdio bridge (`wealthfolio mcp serve`) — deferred; no `apps/cli` |
| Self-hosted `/mcp` when `WF_MCP_ENABLED=true`                 | Mobile-local MCP                                                     |
| Scoped Personal Access Tokens + Settings → AI agent access UI | Launchable stdio server for plugin `.mcp.json`                       |

Do **not** add a plugin-root `.mcp.json` that pretends to start Wealthfolio.
Clients connect to a **running** desktop app or web server with a bearer token.

Product guide: https://wealthfolio.app/docs/guide/mcp-server/  
Design notes: `docs/architecture/cli-mcp-agent-access.md`

## Enable and authenticate

1. Open **Settings → AI agent access**.
2. Desktop: enable the master toggle, Start the server, note the port.  
   Self-hosted: set `WF_MCP_ENABLED=true` (see `.env.web.example`; default
   `false`). Non-loopback listen addresses require app auth
   (`WF_AUTH_PASSWORD_HASH` or OIDC). Optional: `WF_MCP_ALLOWED_HOSTS`,
   `WF_MCP_AUDIT_ENABLED`. Compose already forwards `WF_MCP_ENABLED` and
   `WF_MCP_AUDIT_ENABLED`; add `WF_MCP_ALLOWED_HOSTS` yourself (compose override
   / environment entry) if you want Host pinning — unset disables host
   validation in the server.
3. Create a Personal Access Token. Prefer the **Read-only** preset unless writes
   are required. Copy the token once; the UI also offers ready-to-paste Claude
   Code / Codex / JSON snippets.

Grant the narrowest scopes. Write scopes can change activities, spending,
budgets, accounts, holdings, or market data depending on what you tick.

## Client configuration (replace PORT and YOUR_TOKEN)

### Claude Code

Prefer a `.mcp.json` (or user MCP config) entry that expands the token from the
environment at runtime, so it never appears in process arguments:

```json
{
  "mcpServers": {
    "wealthfolio": {
      "type": "http",
      "url": "http://127.0.0.1:PORT/mcp",
      "headers": {
        "Authorization": "Bearer ${WEALTHFOLIO_TOKEN}"
      }
    }
  }
}
```

Export `WEALTHFOLIO_TOKEN` in the environment that launches Claude Code (Claude
Code expands `${VAR}` in `url` and `headers`; see
https://code.claude.com/docs/en/mcp). Unset it when finished.

One-shot CLI registration (known limit: the shell expands `$WEALTHFOLIO_TOKEN`
into `claude`'s argv, so the token is briefly visible in that process's argument
list). Keep the variable unexported and clear it afterwards:

```bash
read -rs WEALTHFOLIO_TOKEN
typeset +x WEALTHFOLIO_TOKEN
claude mcp add --scope user --transport http wealthfolio http://127.0.0.1:PORT/mcp --header "Authorization: Bearer $WEALTHFOLIO_TOKEN"
unset WEALTHFOLIO_TOKEN
```

Avoid typing the token on the command line (shell history). The client may still
write the resolved header into its own config.

### Codex / ChatGPT desktop (`~/.codex/config.toml`)

```toml
[mcp_servers.wealthfolio]
url = "http://127.0.0.1:PORT/mcp"
http_headers = { Authorization = "Bearer YOUR_TOKEN" }
tool_timeout_sec = 120
```

Or use `bearer_token_env_var = "WEALTHFOLIO_TOKEN"` instead of embedding the
token.

### Cursor / similar JSON hosts

```json
{
  "mcpServers": {
    "wealthfolio": {
      "type": "http",
      "url": "http://127.0.0.1:PORT/mcp",
      "headers": { "Authorization": "Bearer YOUR_TOKEN" }
    }
  }
}
```

Self-hosted users point `url` at their server origin’s `/mcp`. Remote origins
must use HTTPS or a trusted encrypted tunnel; plain HTTP applies only to
loopback addresses. Keep any `X-WF-Profile-Id` header from the UI-generated
snippet: omission selects the default profile, so a token minted in a
non-default profile will not authenticate against that profile without the
header.

## Agent behavior

- Tools are labeled read-only or write. Draft/suggest tools preview only and do
  not persist until a commit/apply tool runs under the right scopes.
- After changing token permissions, refresh or reconnect the client so the tool
  list updates.
- Never log tokens or financial payloads.

When changing MCP or agent-tools code in this repo, follow the `wealthfolio`
skill validation rules and keep Tauri (`apps/tauri/src/mcp/`) and server
(`apps/server/src/mcp/`) paths in sync with the shared crate.
