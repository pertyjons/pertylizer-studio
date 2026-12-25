//! Private rmcp fixture. No routes are installed on the shipping Studio server.
use super::*;
pub(super) mod editing;
use pert_ui::{Capacity, UiSender, testing::HostIntegration};
use rmcp::{
    RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolRequestParams, CallToolResponse, CallToolResult, RequestId},
    service::{RequestContext, serve_directly},
    tool, tool_handler, tool_router,
};
use serde_json::json;
use std::task::{Context, Poll, Waker};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Card {}

struct Query {
    reply: oneshot::Sender<CallToolResult>,
    cancel: CancellationToken,
}

struct Probe {
    tools: ToolRouter<Self>,
    inspection: Option<UiSender<Query>>,
    input: Option<tokio::sync::mpsc::Sender<Query>>,
}

impl Probe {
    fn new(
        inspection: Option<UiSender<Query>>,
        input: Option<tokio::sync::mpsc::Sender<Query>>,
    ) -> Self {
        let mut tools = Self::tool_router();
        if inspection.is_none() {
            tools.remove_route("inspect_card");
        }
        if input.is_none() {
            tools.remove_route("enter_frequency");
        }
        Self {
            tools,
            inspection,
            input,
        }
    }
}

#[tool_router]
impl Probe {
    // A single synthetic gesture, never arbitrary keys, text or selectors.
    #[tool(description = "Enter the Connection Lab frequency example.")]
    async fn enter_frequency(
        &self,
        Parameters(_): Parameters<Card>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let Some(sender) = &self.input else {
            return input_error("Input unavailable");
        };
        let (reply, result) = oneshot::channel();
        if let Err(error) = sender.try_send(Query {
            reply,
            cancel: ctx.ct,
        }) {
            return input_error(match error {
                tokio::sync::mpsc::error::TrySendError::Full(_) => "Input queue full",
                tokio::sync::mpsc::error::TrySendError::Closed(_) => "Input queue closed",
            });
        }
        // Only the owner knows whether cancellation preceded the edit.
        result
            .await
            .unwrap_or_else(|_| input_error("Input outcome unknown"))
    }

    #[tool(description = "Inspect the visible oscillator frequency control in Connection Lab.")]
    async fn inspect_card(
        &self,
        Parameters(_): Parameters<Card>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let Some(sender) = &self.inspection else {
            return refused();
        };
        let (reply, result) = oneshot::channel();
        if sender
            .send(Query {
                reply,
                cancel: ctx.ct.clone(),
            })
            .is_err()
        {
            return refused();
        }
        ctx.ct
            .run_until_cancelled(result)
            .await
            .and_then(Result::ok)
            .unwrap_or_else(refused)
    }
}

#[tool_handler(router = self.tools)]
impl ServerHandler for Probe {}

fn input_error(message: &str) -> CallToolResult {
    CallToolResult::structured_error(json!({"message":message}))
}

fn refused() -> CallToolResult {
    CallToolResult::structured_error(json!({"message":"Inspection unavailable"}))
}

fn read(ui: &Runtime, widget: &WidgetId) -> Checked<CallToolResult> {
    let record = inspect(ui, widget)?;
    if record.window != ui.current_window().id() {
        return Err("Wrong window".into());
    }
    center(&record)?;
    let Some(SemanticValue::Text(display)) = record.details.semantics.and_then(|s| s.value) else {
        return Err("Missing display value".into());
    };
    Ok(CallToolResult::structured(
        json!({"display":display,"focused":record.focused}),
    ))
}

fn exercise(mut lab: Option<&mut Lab>) -> TestResult {
    let endpoint = if let Some(lab) = &mut lab {
        let widget = lab.frequency()?;
        Some(
            lab.ui
                .mailbox(Capacity::new(1)?, move |ui: &mut Runtime, query: Query| {
                    if !query.cancel.is_cancelled() && !query.reply.is_closed() {
                        let response = read(ui, &widget).unwrap_or_else(|_| refused());
                        // A cancelled receiver no longer needs this read-only result.
                        let _cancelled = query.reply.send(response);
                    }
                    Ok(())
                })?,
        )
    } else {
        None
    };
    let probe = Probe::new(endpoint.as_ref().map(pert_ui::Mailbox::sender), None);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        // Use the SDK peer for request contexts, without a listener or handshake.
        let (transport, _client) = tokio::io::duplex(4096);
        let host = serve_directly::<RoleServer, _, _, _, _>(probe, transport, None);
        let context = |id| RequestContext::new(RequestId::Number(id), host.peer().clone());
        let service = host.service();
        let tools = service.list_tools(None, context(1)).await?.tools;
        let guessed =
            CallToolRequestParams::new("enter_frequency").with_arguments(Default::default());
        let error = service.call_tool(guessed, context(3)).await.unwrap_err();
        assert_eq!(error.message, "tool not found");
        let mut call = Box::pin(service.call_tool(
            CallToolRequestParams::new("inspect_card").with_arguments(Default::default()),
            context(2),
        ));
        // A permitted call must wait exactly until we pump the UI mailbox.
        // Poll explicitly so an unexpected wait fails without a timer.
        let mut cx = Context::from_waker(Waker::noop());
        if let Some(lab) = lab {
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].name, "inspect_card");
            assert!(call.as_mut().poll(&mut cx).is_pending());
            lab.ui.flush_windows(lab.ui.now())?;
            let Poll::Ready(Ok(CallToolResponse::Complete(result))) = call.as_mut().poll(&mut cx)
            else {
                return Err("Inspection did not complete on UI dispatch".into());
            };
            let target = lab.target(lab.frequency()?)?;
            let SemanticValue::Text(expected) = parameters::shown(&target)? else {
                return Err("Expected frequency text".into());
            };
            assert_eq!(
                result.structured_content,
                Some(json!({"display":expected,"focused":false}))
            );
        } else {
            assert!(tools.is_empty());
            let Poll::Ready(Err(error)) = call.as_mut().poll(&mut cx) else {
                return Err("Guessed inspection route was not rejected".into());
            };
            assert_eq!(error.message, "tool not found");
        }
        drop(call);
        host.cancel().await?;
        Ok(())
    })
}

#[test]
fn music_only_has_no_inspection_route() -> TestResult {
    exercise(None)
}

#[test]
fn inspecting_visible_card_preserves_focus_scroll_and_revision() -> TestResult {
    let mut lab = Lab::new()?;
    let hold = lab.target(child(&lab.ui, &lab.root, "keyboard-hold")?)?;
    input::focus(&mut lab.ui, &hold)?;
    let card = lab.card()?;
    let original = lab.ui.bounds(&card)?;
    let canvas = lab.target(child(&lab.ui, &lab.root, "canvas")?)?;
    input::scroll(&mut lab.ui, &canvas, Point::new(0., 18.)?)?;
    let scrolled = lab.ui.bounds(&card)?;
    assert_ne!(original, scrolled);
    assert_eq!(lab.ui.focused(), Some(hold.widget.clone()));
    let revision = lab.owner.borrow().core.snapshot().revision();
    exercise(Some(&mut lab))?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.ui.focused(), Some(hold.widget));
    assert_eq!(lab.ui.bounds(&card)?, scrolled);
    assert_eq!(lab.owner.borrow().core.snapshot().revision(), revision);
    Ok(())
}
