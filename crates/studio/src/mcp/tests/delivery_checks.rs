//! Exercise the current in-process Studio mailbox without a transport or audio device.
use super::*;
use pert_ui::testing::HostIntegration;

type Reply = oneshot::Receiver<Result<Value, String>>;

fn document() -> Result<Rc<OpenDocument>, Error> {
    Ok(OpenDocument::new(Rc::new(RefCell::new(
        Song::connection_lab()?,
    ))))
}

fn write(doc: &OpenDocument, hz: &str) -> Operation {
    let revision = doc.owner.borrow().core.snapshot().revision();
    Operation::Write(Write {
        document: revision.instance().to_string(),
        expected_revision: revision.to_string(),
        node: "42".into(),
        path: "/frequency".into(),
        native_json: hz.into(),
    })
}

fn enqueue(server: &Server, op: Operation) -> Result<Reply, SendError<()>> {
    let (reply, receiver) = oneshot::channel();
    server
        .sender
        .send(Request {
            op,
            reply,
            cancellation: CancellationToken::new(),
        })
        .map_err(|error| match error {
            SendError::Full(_) => SendError::Full(()),
            SendError::Closed(_) => SendError::Closed(()),
        })?;
    Ok(receiver)
}

#[test]
fn full_queue_refuses_extra_work_and_drains_in_order() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let doc = document()?;
    endpoint.attach(&doc);
    let send = |op| enqueue(&server, op).map_err(|e| format!("{e:?}"));
    let mut first = send(write(&doc, "512.5"))?;
    let mut stale = send(write(&doc, "375"))?;
    let mut reads = (2..QUEUE_CAPACITY)
        .map(|_| send(Operation::Project))
        .collect::<Result<Vec<_>, _>>()?;
    assert!(matches!(
        enqueue(&server, Operation::Project),
        Err(SendError::Full(_))
    ));
    ui.flush_windows(ui.now())?;
    let committed = first.try_recv()??;
    assert_eq!(committed["field"]["native_value"], 512.5);
    assert_eq!(
        stale.try_recv()?.unwrap_err(),
        "Stale or foreign document revision"
    );
    for read in &mut reads {
        assert_eq!(read.try_recv()??["revision"], committed["revision"]);
    }
    assert_eq!(
        call(&mut ui, &server, Operation::Project)??["revision"],
        committed["revision"]
    );
    drop(endpoint);
    assert!(matches!(
        enqueue(&server, Operation::Project),
        Err(SendError::Closed(_))
    ));
    Ok(())
}

#[test]
fn dropped_reply_and_replacement_respect_dispatch_and_commit() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    let (endpoint, server) = Endpoint::channel(&mut ui)?;
    let original = document()?;
    endpoint.attach(&original);
    let old = original.owner.borrow().core.snapshot().revision();
    let send = |op| enqueue(&server, op).map_err(|e| format!("{e:?}"));
    drop(send(write(&original, "375"))?);
    ui.flush_windows(ui.now())?;
    assert_eq!(original.owner.borrow().core.snapshot().revision(), old);

    let mut waiting = send(write(&original, "400"))?;
    let replacement = document()?;
    let before = replacement.owner.borrow().core.snapshot().revision();
    endpoint.attach(&replacement);
    ui.flush_windows(ui.now())?;
    assert_eq!(
        waiting.try_recv()?.unwrap_err(),
        "The requested document is no longer open"
    );
    assert_eq!(original.owner.borrow().core.snapshot().revision(), old);
    assert_eq!(
        replacement.owner.borrow().core.snapshot().revision(),
        before
    );

    let unread = send(write(&replacement, "512.5"))?;
    ui.flush_windows(ui.now())?;
    drop(unread);
    let song = replacement.owner.borrow();
    assert_ne!(song.core.snapshot().revision(), before);
    assert_eq!(
        song.read_field(node_id("42")?, "/frequency")?["native_value"],
        512.5
    );
    Ok(())
}
