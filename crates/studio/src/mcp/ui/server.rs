//! Hands the client's calls to its session, and keeps images out of replies.
use super::capture::{self, Encoded, Images};
use pert_ui_mcp::{ToolDescription, ToolError, ToolFailure, ToolHost, ToolSession};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::oneshot;

const CAPTURE: &str = "ui_capture";
/// How long an image may take to write.
const TIME: Duration = Duration::from_secs(5);

pub(super) struct Server {
    session: Arc<ToolSession>,
    images: Images,
}

impl Server {
    pub(super) fn new(session: Arc<ToolSession>, images: Images) -> Self {
        Self { session, images }
    }

    async fn call(&self, name: &str, arguments: Value) -> Result<Value, ToolError> {
        if name == CAPTURE {
            self.images.check().map_err(refused)?;
        }
        let output = self.session.call(name, arguments).await?;
        let mut body = output.structured;
        for png in output.images {
            body["path"] = json!(self.keep(png).await?);
        }
        Ok(body)
    }

    /// Writes an image to a private file. A slow file system holds up neither this
    /// thread nor the end of the session.
    pub(super) async fn keep(&self, png: Vec<u8>) -> Result<PathBuf, ToolError> {
        let image = Encoded::image(png).map_err(refused)?;
        if self.session.is_closed() {
            return Err(ToolError::Closed);
        }
        let (done, saved) = oneshot::channel();
        let images = self.images.clone();
        std::thread::Builder::new()
            .name("studio-ui-image".into())
            .spawn(move || {
                let saved = images.write(&image, || !done.is_closed());
                // Nobody may wait any more. The file then ends with the session.
                drop(done.send(saved));
            })
            .map_err(|error| ToolError::Thread(error.to_string()))?;
        let late = || ToolFailure::new(capture::FAILED, "The file was not ready in time");
        tokio::select! {
            saved = tokio::time::timeout(TIME, saved) => match saved {
                Ok(Ok(path)) => path.map_err(refused),
                _ => Err(refused(late())),
            },
            () = self.session.closed() => Err(ToolError::Closed),
        }
    }
}

/// A file that could not be made, as Studio's own tools tell it.
fn refused(failure: ToolFailure) -> ToolError {
    ToolError::Application(failure.into())
}

/// Only text, because structured content would send the same JSON twice.
fn text(body: &Value) -> Vec<ContentBlock> {
    vec![ContentBlock::text(body.to_string())]
}

fn listed(tool: &ToolDescription) -> Result<Tool, ErrorData> {
    let mut entry = tool.to_mcp_json();
    if tool.name == CAPTURE {
        let description = format!(
            "{} In Studio the answer has no image: `path` names a PNG file that is deleted when Studio closes. A session gets at most 16 files. Prefer ui_inspect, and use this for what only a picture shows.",
            tool.description
        );
        entry["description"] = description.into();
    }
    serde_json::from_value(entry)
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

impl ServerHandler for Server {
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self.session.tools();
        let tools = tools.iter().map(listed).collect::<Result<_, _>>()?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let result = match self.call(&request.name, arguments).await {
            Ok(body) => CallToolResult::success(text(&body)),
            Err(ToolError::UnknownTool) => {
                return Err(ErrorData::invalid_params("tool not found", None));
            }
            Err(error) => CallToolResult::error(text(&error.to_mcp_json()["structuredContent"])),
        };
        Ok(result.into())
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "pertylizer-studio-ui",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(ToolHost::INSTRUCTIONS)
    }
}
