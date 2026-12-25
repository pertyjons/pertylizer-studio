//! The MCP tools.
use super::*;

#[derive(Clone)]
pub(super) struct Server {
    pub(super) sender: UiSender<Request>,
    pub(super) tools: ToolRouter<Self>,
}

impl Server {
    pub(super) async fn call(
        &self,
        op: Operation,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let (reply, receive) = oneshot::channel();
        let result = match self.sender.send(Request {
            op,
            reply,
            cancellation: context.ct.clone(),
        }) {
            Ok(()) => match context.ct.run_until_cancelled(receive).await {
                None => Err("MCP request cancelled".into()),
                Some(result) => {
                    result.unwrap_or_else(|_| Err("Studio closed before delivery".into()))
                }
            },
            Err(SendError::Full(_)) => Err("Studio V2 request queue is full".into()),
            Err(SendError::Closed(_)) => Err("Studio V2 endpoint is closed".into()),
        };
        match result {
            Ok(value) => CallToolResult::structured(value),
            Err(message) => CallToolResult::structured_error(json!({"message":message})),
        }
    }
}

#[tool_router(vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Discover the open native V2 document, its current revision and all parameter node IDs."
    )]
    pub(super) async fn v2_project(
        &self,
        Parameters(_args): Parameters<Project>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.call(Operation::Project, context).await
    }
    #[tool(
        description = "List this node's static or program-declared fields, native values, units and available range metadata."
    )]
    async fn v2_parameters(
        &self,
        Parameters(args): Parameters<Node>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.call(Operation::List(args), context).await
    }
    #[tool(
        description = "Read one V2 field in native units, including its parameter metadata and current revision."
    )]
    async fn v2_read_parameter(
        &self,
        Parameters(args): Parameters<Field>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.call(Operation::Read(args), context).await
    }
    #[tool(
        description = "Set one V2 field in native serialized units at the expected revision; returns the committed value."
    )]
    async fn v2_write_parameter(
        &self,
        Parameters(args): Parameters<Write>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.call(Operation::Write(args), context).await
    }
}

#[tool_handler(router = self.tools)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("pertylizer-studio-v2", env!("CARGO_PKG_VERSION")),
        )
    }
}
