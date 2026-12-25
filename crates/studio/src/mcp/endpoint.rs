//! The open document that serves MCP requests.
use super::*;

type CurrentDocument = Rc<RefCell<std::rc::Weak<OpenDocument>>>;

/// Swapping a document changes the handler used by the single MCP transport.
pub(crate) struct Endpoint {
    pub(super) current: CurrentDocument,
    // Dropping it closes the queue, so a later request fails at once.
    pub(super) _requests: Mailbox<Request>,
}

impl Endpoint {
    pub(super) fn channel(ui: &mut Runtime) -> Result<(Rc<Self>, Server), RuntimeError> {
        let current: CurrentDocument = Rc::default();
        let target = current.clone();
        // A sent request wakes the application and is delivered even while
        // every native window is hidden; an empty queue schedules no wake.
        let requests = ui.mailbox(
            Capacity::new(QUEUE_CAPACITY)?,
            move |_: &mut Runtime, request: Request| {
                if request.reply.is_closed() || request.cancellation.is_cancelled() {
                    return Ok(());
                }
                let result = match target.borrow().upgrade() {
                    Some(session) => request.op.run(&session).map_err(|error| error.to_string()),
                    None => Err("No document is open".into()),
                };
                // A caller may have cancelled during the synchronous UI operation.
                let _cancelled = request.reply.send(result);
                Ok(())
            },
        )?;
        let server = Server {
            sender: requests.sender(),
            tools: Server::tool_router(),
        };
        Ok((
            Rc::new(Self {
                current,
                _requests: requests,
            }),
            server,
        ))
    }
    pub fn start(ui: &mut Runtime) -> Result<Rc<Self>, RuntimeError> {
        let (endpoint, server) = Self::channel(ui)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(pert_ui::ApplicationError::new)?;
        std::thread::Builder::new()
            .name("studio-v2-mcp".into())
            .spawn(move || {
                let result = runtime.block_on(async {
                    let service = server.serve(rmcp::transport::stdio()).await?;
                    service.waiting().await?;
                    Ok::<_, Error>(())
                });
                if let Err(error) = result {
                    eprintln!("Studio V2 MCP: {error}");
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        Ok(endpoint)
    }

    pub fn attach(&self, session: &Rc<OpenDocument>) {
        self.current.replace(Rc::downgrade(session));
    }
}

/// The open document. Its controls follow every edit through the document
/// itself. Reopening replaces this association atomically.
pub(crate) struct OpenDocument {
    pub(super) owner: Rc<RefCell<Song>>,
}

impl OpenDocument {
    pub fn new(owner: Rc<RefCell<Song>>) -> Rc<Self> {
        Rc::new(Self { owner })
    }

    pub(super) fn write(&self, args: Write) -> Result<Value, Error> {
        let node = node_id(&args.node)?;
        let mut song = self.owner.borrow_mut();
        let before = song.core.snapshot().revision();
        song.write_field_json(
            args.expected_revision.parse()?,
            node,
            &args.path,
            &args.native_json,
        )?;
        let after = song.core.snapshot().revision();
        let field = song.read_field(node, &args.path);
        drop(song);
        if after == before {
            return field;
        }
        // Both the canonical readback and a control can refuse the change. No
        // fallible step after these can leave a committed edit.
        match field.and_then(|field| {
            crate::song::follow_node(&self.owner, node)?;
            Ok(field)
        }) {
            Ok(field) => Ok(field),
            Err(error) => {
                crate::song::restore(&mut self.owner.borrow_mut(), after).map_err(|restore| {
                    format!(
                        "Edit failed ({error}) and restoring the document also failed ({restore})"
                    )
                })?;
                // The document is whole again, so a control that still
                // refuses is only reported.
                let shown = match crate::song::follow_node(&self.owner, node) {
                    Ok(()) => String::new(),
                    Err(view) => format!(" A control could not follow: {view}"),
                };
                Err(
                    format!("Studio restored the document after the edit failed: {error}.{shown}")
                        .into(),
                )
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn write_for_test(
    owner: Rc<RefCell<Song>>,
    node: NodeId,
    path: &str,
    value: &str,
) -> Result<Value, Error> {
    let revision = owner.borrow().core.snapshot().revision();
    Operation::Write(Write {
        document: revision.instance().to_string(),
        expected_revision: revision.to_string(),
        node: node.as_u64().to_string(),
        path: path.into(),
        native_json: value.into(),
    })
    .run(&OpenDocument::new(owner))
}
