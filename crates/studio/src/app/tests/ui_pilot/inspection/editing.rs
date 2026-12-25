//! Only a host holding both input and frequency authority installs this route.
//! The selected widget and document stay on the owner thread throughout.
use super::*;
use tokio::sync::mpsc;

#[derive(Clone, Copy)]
enum Permission {
    InputOnly,
    FrequencyOnly,
    Both,
}

#[derive(Clone, Copy)]
enum Scenario {
    Unchanged,
    Hide,
    Replace,
    Revoke,
    Cancel,
    CancelAfterCommit,
    Edit,
}

fn sender(permission: Permission, tx: mpsc::Sender<Query>) -> Option<mpsc::Sender<Query>> {
    matches!(permission, Permission::Both).then_some(tx)
}

#[test]
fn neither_input_nor_effect_alone_enables_editing() {
    for permission in [Permission::InputOnly, Permission::FrequencyOnly] {
        let (tx, _rx) = mpsc::channel(1);
        let probe = Probe::new(None, sender(permission, tx));
        assert!(probe.tools.list_all().is_empty());
        assert!(probe.tools.get("enter_frequency").is_none());
    }
}

fn intervene(
    lab: &mut Lab,
    action: Scenario,
    cancel: &CancellationToken,
    permission: &mut Permission,
) -> TestResult {
    match action {
        Scenario::Hide => {
            let tabs = child(&lab.ui, &lab.root, "views")?;
            lab.ui.reveal_child(&tabs, "mixer")?;
            Driver::new(&mut lab.ui).settle()?;
            assert!(!inspect(&lab.ui, &lab.frequency()?)?.visible);
        }
        Scenario::Replace => *lab = Lab::new()?,
        Scenario::Revoke => *permission = Permission::InputOnly,
        Scenario::Cancel => cancel.cancel(),
        Scenario::Edit => {
            crate::mcp::write_for_test(lab.owner.clone(), lab.node, "/phase", "0.25")
                .map_err(|e| e as Box<dyn std::error::Error>)?;
            Driver::new(&mut lab.ui).settle()?;
        }
        Scenario::Unchanged | Scenario::CancelAfterCommit => (),
    }
    Ok(())
}

pub(in crate::app::tests::ui_pilot) fn enter(lab: &mut Lab, widget: WidgetId) -> TestResult {
    if widget != lab.frequency()? && widget != lab.inspector_frequency()? {
        return Err("Not a frequency control".into());
    }
    exercise_edit(lab, widget, Scenario::Unchanged)
}

fn exercise_edit(lab: &mut Lab, widget: WidgetId, action: Scenario) -> TestResult {
    let target = lab.target(widget)?;
    let owner = Rc::downgrade(&lab.owner);
    let revision = lab.owner.borrow().core.snapshot().revision();
    let mut permission = Permission::Both;
    // Drive the owner between SDK polls, outside any nested UI event loop.
    let (tx, mut requests) = mpsc::channel(1);
    let probe = Probe::new(None, sender(permission, tx));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (transport, _client) = tokio::io::duplex(4096);
        let host = serve_directly::<RoleServer, _, _, _, _>(probe, transport, None);
        let context = |id| RequestContext::new(RequestId::Number(id), host.peer().clone());
        let service = host.service();
        let tools = service.list_tools(None, context(1)).await?.tools;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "enter_frequency");
        let request =
            CallToolRequestParams::new("enter_frequency").with_arguments(Default::default());
        let ctx = context(2);
        let cancel = ctx.ct.clone();
        let mut call = Box::pin(service.call_tool(request, ctx));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(call.as_mut().poll(&mut cx).is_pending());
        intervene(lab, action, &cancel, &mut permission)?;
        let query = requests.try_recv()?;
        let before = lab.ui.inspect();
        let current = lab.owner.borrow().core.snapshot().revision();
        let response = if !matches!(permission, Permission::Both) {
            input_error("Permission revoked")
        } else if query.cancel.is_cancelled() || query.reply.is_closed() {
            input_error("Input cancelled")
        } else if !owner.ptr_eq(&Rc::downgrade(&lab.owner)) {
            input_error("Document replaced")
        } else if revision != current {
            input_error("Revision changed")
        } else if ready(&lab.ui, &target).is_err() {
            input_error("Target unavailable")
        } else {
            edit(&mut lab.ui, &target, "512.5")?;
            assert_ne!(lab.owner.borrow().core.snapshot().revision(), current);
            if matches!(action, Scenario::CancelAfterCommit) {
                cancel.cancel();
            }
            CallToolResult::structured(json!({"entered":true}))
        };
        assert!(query.reply.send(response).is_ok());
        let Poll::Ready(Ok(CallToolResponse::Complete(result))) = call.as_mut().poll(&mut cx)
        else {
            return Err("Missing input outcome".into());
        };
        let expected = match action {
            Scenario::Hide => "Target unavailable",
            Scenario::Replace => "Document replaced",
            Scenario::Revoke => "Permission revoked",
            Scenario::Cancel => "Input cancelled",
            Scenario::Edit => "Revision changed",
            Scenario::Unchanged | Scenario::CancelAfterCommit => {
                assert_eq!(result.structured_content, Some(json!({"entered":true})));
                assert_eq!(lab.field()?["native_value"], 512.5);
                drop(call);
                host.cancel().await?;
                return Ok(());
            }
        };
        assert_eq!(result.is_error, Some(true));
        assert_eq!(result.structured_content, Some(json!({"message":expected})));
        assert_eq!(lab.ui.inspect(), before);
        assert_eq!(lab.owner.borrow().core.snapshot().revision(), current);
        drop(call);
        host.cancel().await?;
        Ok(())
    })
}

#[test]
fn late_cancellation_preserves_the_committed_outcome() -> TestResult {
    let mut lab = Lab::new()?;
    let widget = lab.frequency()?;
    exercise_edit(&mut lab, widget, Scenario::CancelAfterCommit)
}

#[test]
fn queued_input_cannot_follow_a_replacement_or_survive_loss_of_authority() -> TestResult {
    for action in [
        Scenario::Hide,
        Scenario::Replace,
        Scenario::Revoke,
        Scenario::Cancel,
        Scenario::Edit,
    ] {
        let mut lab = Lab::new()?;
        let widget = lab.frequency()?;
        exercise_edit(&mut lab, widget, action)?;
    }
    Ok(())
}
