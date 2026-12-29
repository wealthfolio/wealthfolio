//! Manual `ServerHandler` implementation over the agent-tools catalog.
//!
//! Tools are registered at runtime from `AgentToolCatalog` (no proc
//! macros). Authorization is read per-request from the
//! [`crate::auth::McpAuthContext`] that host middleware injected into the
//! HTTP request extensions (rmcp forwards `http::request::Parts` into the
//! request context). Missing auth context fails closed.

use std::sync::Arc;

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData as McpError,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use wealthfolio_agent_tools::{
    AgentEnvironment, AgentToolAccess, AgentToolCatalog, AgentToolError,
};

use crate::audit::{AuditOutcome, AuditSink, McpAuditEntry};
use crate::auth::McpAuthContext;

/// MCP server handler backed by the shared agent-tool catalog.
///
/// Cheap to clone: the Streamable HTTP transport constructs one handler
/// per session via the service factory.
#[derive(Clone)]
pub struct WealthfolioMcpHandler {
    env: Arc<dyn AgentEnvironment>,
    catalog: Arc<AgentToolCatalog>,
    audit: Option<Arc<dyn AuditSink>>,
    instructions: Option<String>,
}

impl WealthfolioMcpHandler {
    pub fn new(
        env: Arc<dyn AgentEnvironment>,
        catalog: Arc<AgentToolCatalog>,
        audit: Option<Arc<dyn AuditSink>>,
        instructions: Option<String>,
    ) -> Self {
        Self {
            env,
            catalog,
            audit,
            instructions,
        }
    }

    /// Pull the auth context the host middleware injected; fail closed.
    fn auth_context(ctx: &RequestContext<RoleServer>) -> Result<McpAuthContext, McpError> {
        ctx.extensions
            .get::<http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<McpAuthContext>())
            .cloned()
            .ok_or_else(|| {
                McpError::invalid_request(
                    "missing authentication context; the MCP endpoint must be served behind \
                     Wealthfolio's auth middleware",
                    None,
                )
            })
    }

    /// MCP session id for audit grouping (`Mcp-Session-Id` header). Protocol
    /// 2026-07-28 has no sessions, so those calls record `"stateless"`; the
    /// actor fingerprint still names the token.
    fn session_id(ctx: &RequestContext<RoleServer>) -> String {
        ctx.extensions
            .get::<http::request::Parts>()
            .and_then(|parts| parts.headers.get("mcp-session-id"))
            .and_then(|value| value.to_str().ok())
            .unwrap_or("stateless")
            .to_string()
    }

    /// Persist an audit entry, awaited before the tool result returns so the
    /// row is durable — a mutation must never commit without its audit trail
    /// (e.g. if the process exits right after the call).
    async fn audit(&self, entry: McpAuditEntry) {
        if let Some(sink) = &self.audit {
            sink.record(entry).await;
        }
    }

    fn audit_entry(
        auth: &McpAuthContext,
        session_id: String,
        tool: &str,
        args_summary: serde_json::Value,
        outcome: AuditOutcome,
        error_message: Option<String>,
    ) -> McpAuditEntry {
        McpAuditEntry {
            session_id,
            actor_kind: auth.actor_kind,
            actor_fingerprint: auth.actor_fingerprint.clone(),
            tool: tool.to_string(),
            scopes: auth
                .granted_scopes
                .iter()
                .map(|s| s.as_str().to_string())
                .collect(),
            args_summary,
            outcome,
            error_message,
        }
    }

    fn to_mcp_tool(tool: &Arc<dyn wealthfolio_agent_tools::AgentTool>) -> Tool {
        let schema = match tool.input_schema() {
            serde_json::Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        let title = tool_title(tool.name());
        // Draft and suggest tools return previews; only write tools save.
        let read_only = tool.access_level() != AgentToolAccess::Write;
        let mut annotations = ToolAnnotations::with_title(title.clone()).read_only(read_only);
        if !read_only {
            annotations = annotations.destructive(!tool.is_additive());
        }
        Tool::new(tool.name(), tool.description(), Arc::new(schema))
            .with_title(title)
            .annotate(annotations)
    }
}

/// Display title from the stable tool name: `get_net_worth` → "Get net worth".
fn tool_title(name: &str) -> String {
    let words = name.replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

/// Whether a write tool checked its input and saved nothing. Its content says
/// so with `committed: false` and the reasons, but a client that reads only
/// the call's status must not take it for a save.
fn refused_commit(access: AgentToolAccess, content: &serde_json::Value) -> bool {
    access == AgentToolAccess::Write && content.get("committed") == Some(&false.into())
}

impl ServerHandler for WealthfolioMcpHandler {
    fn get_info(&self) -> ServerConfig {
        let mut server_info = Implementation::default();
        server_info.name = "wealthfolio".into();
        server_info.version = env!("CARGO_PKG_VERSION").into();

        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = server_info;
        info.instructions = self.instructions.clone();
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let auth = Self::auth_context(&ctx)?;
        let tools = self
            .catalog
            .iter()
            .filter(|tool| auth.granted_scopes.grants_all(tool.required_scopes()))
            .map(Self::to_mcp_tool)
            .collect();
        Ok(ListToolsResult {
            tools,
            ..ListToolsResult::default()
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.catalog.get(name).map(Self::to_mcp_tool)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let auth = Self::auth_context(&ctx)?;
        let session_id = Self::session_id(&ctx);
        let name = request.name.as_ref();

        let Some(tool) = self.catalog.get(name) else {
            // Audit name-probing too: unknown-tool calls must leave a trace.
            let message = format!("unknown tool: {name}");
            self.audit(Self::audit_entry(
                &auth,
                session_id,
                name,
                serde_json::Value::Null,
                AuditOutcome::Error,
                Some(message.clone()),
            ))
            .await;
            return Err(McpError::invalid_params(message, None));
        };

        let args = request
            .arguments
            .map(serde_json::Value::Object)
            .unwrap_or_else(|| serde_json::json!({}));
        let args_summary = tool.sanitize_args_for_audit(&args);

        let result = self
            .catalog
            .execute(self.env.clone(), &auth.granted_scopes, name, args)
            .await;

        match result {
            Ok(output) => {
                let refused = refused_commit(tool.access_level(), &output.content);
                self.audit(Self::audit_entry(
                    &auth,
                    session_id,
                    name,
                    args_summary,
                    if refused {
                        AuditOutcome::Error
                    } else {
                        AuditOutcome::Success
                    },
                    refused.then(|| "refused: nothing was saved".to_string()),
                ))
                .await;
                let text =
                    serde_json::to_string(&output.content).unwrap_or_else(|_| "{}".to_string());
                let content = vec![ContentBlock::text(text)];
                let mut result = if refused {
                    CallToolResult::error(content)
                } else {
                    CallToolResult::success(content)
                };
                result.structured_content = Some(output.content);
                Ok(result.into())
            }
            Err(err @ AgentToolError::ScopeDenied { .. }) => {
                let message = err.to_string();
                self.audit(Self::audit_entry(
                    &auth,
                    session_id,
                    name,
                    args_summary,
                    AuditOutcome::Denied,
                    Some(message.clone()),
                ))
                .await;
                Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into())
            }
            Err(err) => {
                let message = err.to_string();
                self.audit(Self::audit_entry(
                    &auth,
                    session_id,
                    name,
                    args_summary,
                    AuditOutcome::Error,
                    Some(message.clone()),
                ))
                .await;
                Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MCP write tools that only add data. Every other write tool changes or
    /// removes existing data: creating or importing activities can rewrite an
    /// asset's quote mode and that day's manual quote, and linking transfers
    /// rewrites both legs.
    const ADDITIVE_TOOLS: &[&str] = &[
        "commit_alternative_asset",
        "commit_categorization_rule",
        "create_custom_provider",
    ];

    #[test]
    fn mcp_catalog_labels_each_tool_read_only_or_write() {
        let catalog = AgentToolCatalog::mcp_catalog();
        let mut titles = std::collections::HashSet::new();
        let mut additive = Vec::new();
        for tool in catalog.iter() {
            let name = tool.name();
            let mcp_tool = WealthfolioMcpHandler::to_mcp_tool(tool);
            let annotations = mcp_tool.annotations.as_ref().expect("tool has annotations");
            let title = mcp_tool.title.as_deref().expect("tool has a title");
            assert_eq!(annotations.title.as_deref(), Some(title), "{name}");
            assert!(titles.insert(title.to_string()), "duplicate title {title}");

            let is_write = tool.access_level() == AgentToolAccess::Write;
            assert_eq!(annotations.read_only_hint, Some(!is_write), "{name}");
            if is_write {
                if !annotations
                    .destructive_hint
                    .expect("write tools state destructiveHint")
                {
                    additive.push(name);
                }
            } else {
                assert_eq!(annotations.destructive_hint, None, "{name}");
            }
        }
        additive.sort_unstable();
        assert_eq!(additive, ADDITIVE_TOOLS);
    }

    #[test]
    fn only_a_write_that_saved_nothing_is_refused() {
        let refused = serde_json::json!({ "committed": false });
        assert!(refused_commit(AgentToolAccess::Write, &refused));
        assert!(!refused_commit(AgentToolAccess::Draft, &refused));
        for content in [
            serde_json::json!({ "committed": true }),
            serde_json::json!({ "draftStatus": "applied" }),
        ] {
            assert!(!refused_commit(AgentToolAccess::Write, &content));
        }
    }

    #[test]
    fn tool_titles_read_as_words() {
        assert_eq!(tool_title("get_net_worth"), "Get net worth");
        assert_eq!(
            tool_title("unlink_transfer_activities"),
            "Unlink transfer activities"
        );
    }
}
