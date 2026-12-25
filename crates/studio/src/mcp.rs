//! Native V2 parameter tools served over MCP stdio by the Studio process.
mod endpoint;
mod protocol;
mod server;
#[cfg(test)]
pub(crate) use endpoint::write_for_test;
pub(crate) use endpoint::{Endpoint, OpenDocument};
use protocol::{Field, Node, Operation, Project, Request, Write, node_id};
use server::Server;

use crate::{document::Error, song::Song};
use pert_ui::{Capacity, Mailbox, Runtime, RuntimeError, SendError, UiSender};
use perty_project::identity::NodeId;
use rmcp::{RoleServer, service::RequestContext};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const QUEUE_CAPACITY: usize = 32;

#[cfg(target_os = "linux")]
pub(crate) mod local;
#[cfg(target_os = "linux")]
mod pipes;
#[cfg(target_os = "linux")]
pub(crate) mod ui;

#[cfg(test)]
mod tests;
