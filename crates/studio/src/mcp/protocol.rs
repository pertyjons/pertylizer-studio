//! Tool arguments and the operations they request.
use super::*;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Project {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Node {
    /// Open document token returned by v2_project.
    pub(super) document: String,
    /// Stable node ID as an unsigned decimal string.
    pub(super) node: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub(super) document: String,
    pub(super) node: String,
    /// Field path returned by v2_parameters.
    pub(super) path: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Write {
    pub(super) document: String,
    pub(super) node: String,
    pub(super) path: String,
    /// Instance-qualified revision returned by the preceding read.
    pub(super) expected_revision: String,
    /// One complete JSON value in native serialized units. Preserve the numeric token exactly.
    pub(super) native_json: String,
}

pub(super) enum Operation {
    Project,
    List(Node),
    Read(Field),
    Write(Write),
}

pub(super) fn node_id(text: &str) -> Result<NodeId, Error> {
    let id = text.parse::<u64>()?;
    if id.to_string() != text {
        return Err("Node ID must be a canonical unsigned decimal string".into());
    }
    Ok(id.try_into()?)
}

pub(super) struct Request {
    pub(super) cancellation: CancellationToken,
    pub(super) op: Operation,
    pub(super) reply: oneshot::Sender<Result<Value, String>>,
}

impl Operation {
    pub(super) fn run(self, session: &OpenDocument) -> Result<Value, Error> {
        let before = session.owner.borrow().core.snapshot().revision();
        let token = before.instance().to_string();
        let document = match &self {
            Self::Project => None,
            Self::List(args) => Some(&args.document),
            Self::Read(args) => Some(&args.document),
            Self::Write(args) => Some(&args.document),
        };
        if document.is_some_and(|document| document != &token) {
            return Err("The requested document is no longer open".into());
        }
        let mut result = match self {
            Self::Project => {
                let nodes: Vec<_> = session.owner.borrow().parameter_nodes()?.into_iter().map(|(graph,node,variant)| {
                    json!({"graph":graph.as_u64().to_string(),"node":node.as_u64().to_string(),"variant":variant})
                }).collect();
                json!({"nodes":nodes})
            }
            Self::List(args) => {
                json!({"fields":session.owner.borrow().parameters(node_id(&args.node)?)?})
            }
            Self::Read(args) => {
                json!({"field":session.owner.borrow().read_field(node_id(&args.node)?, &args.path)?})
            }
            Self::Write(args) => json!({"field":session.write(args)?}),
        };
        result["document"] = json!(token);
        result["revision"] = json!(
            session
                .owner
                .borrow()
                .core
                .snapshot()
                .revision()
                .to_string()
        );
        Ok(result)
    }
}
