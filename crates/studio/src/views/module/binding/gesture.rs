//! Drafts, previews and commits of one gesture.
use super::*;

type Proposal<T> = (RemoteCommit<T>, Option<ExpectedRevision>);

struct Gesture<T> {
    token: EditToken,
    base: T,
    checked: Option<ExpectedRevision>,
    superseded: bool,
}

impl<T: Scalar> Gesture<T> {
    // Revalidate this field once per revision. An unrelated project edit
    // must not freeze the dial or cause the final submission to be rejected.
    pub(super) fn expected(&mut self, target: &Target) -> Option<ExpectedRevision> {
        if self.superseded {
            return None;
        }
        let current = target.revision();
        if self.checked != Some(current) {
            let value = target
                .owner
                .borrow()
                .module_values(target.node)
                .and_then(|values| T::decode(values.get(&target.path).ok_or("Unknown field")?));
            if !value.is_ok_and(|value| value == self.base) {
                self.superseded = true;
                return None;
            }
            self.checked = Some(current);
        }
        self.checked
    }
}

pub(super) struct Preview<T> {
    pub(super) sink: Option<(
        song::DialPreview,
        perty_render::owned_patch::jobs::LiveParameterTarget,
    )>,
    pub(super) convert: fn(&T) -> song::LiveGesture,
}

pub(super) fn bind_with_preview<T: Scalar>(
    ui: &mut Runtime,
    target: &Target,
    suffix: &str,
    spec: ParameterSpec<T>,
    initial: T,
    live: &mut Live,
    preview: Option<Preview<T>>,
) -> Result<Bound<T>, Error> {
    let key = target.path.trim_start_matches('/').replace('/', ".") + suffix;
    let id = {
        let song = target.owner.borrow();
        let session = u128::from_be_bytes(song.core.snapshot().revision().instance().as_bytes());
        song.binding(ParameterId::new(
            session,
            u128::from(target.node.as_u64()),
            key,
        )?)?
    };
    let base = Rc::new(spec.clone());
    let (parameter, host) = ui.remote_parameter(id, spec)?;
    host.resynchronize(initial)?;
    let host = Rc::new(host);
    let bound = Bound {
        parameter,
        host: host.clone(),
        base,
        inline_revision: Rc::default(),
    };
    let responder = bound.clone();
    let at = target.clone();
    let mailbox: Mailbox<Proposal<T>> = ui.mailbox(
        Capacity::new(1)?,
        move |_: &mut Runtime, (request, expected): Proposal<T>| {
            let accepted = if let Some(expected) = expected {
                request
                    .value()
                    .token()
                    .and_then(|token| at.write(expected, &token))
                    .is_ok()
            } else {
                at.status.set("Field changed during the gesture".into())?;
                false
            };
            let disposition = responder.host.respond(
                &request,
                if accepted {
                    AuthorityResponse::Accepted(request.value().clone())
                } else {
                    AuthorityResponse::Rejected
                },
            )?;
            if disposition != ResponseDisposition::Applied {
                return Err(app_error("Project response lost its UI target".into()));
            }
            responder.finish_range(request.expected_revision())?;
            if accepted {
                song::follow_field(&at.owner, at.node, &at.path).map_err(app_error)?;
            }
            Ok(())
        },
    )?;
    // Preview delivery can also end on Escape, capture loss or host replacement.
    let gesture = Rc::new(RefCell::new(None::<Gesture<T>>));
    if let Some(preview) = preview {
        let active = gesture.clone();
        let finish = preview.sink.clone();
        let monitor = host.local_host().on_outcome(move |event| {
            if active
                .borrow()
                .as_ref()
                .is_some_and(|edit| edit.token == event.token)
            {
                active.take();
                if let Some((finish, finish_target)) = &finish {
                    finish(finish_target, &event.token, song::LiveGesture::End);
                }
            }
            Ok(())
        })?;
        live.keep(monitor);
        let active = gesture.clone();
        let at = target.clone();
        host.local_host().on_preview(move |event| {
            let mut active = active.borrow_mut();
            let edit = active.get_or_insert_with(|| Gesture {
                token: event.token.clone(),
                base: event.begin_value.clone(),
                checked: None,
                superseded: false,
            });
            // Even a silent gesture must reject a superseded base on commit.
            if edit.token == event.token
                && edit.expected(&at).is_some()
                && let Some((sink, preview_target)) = &preview.sink
            {
                sink(
                    preview_target,
                    &event.token,
                    (preview.convert)(&event.value),
                );
            }
            Ok(())
        })?;
    }
    let sender = mailbox.sender();
    let at = target.clone();
    host.on_submit(move |request| {
        let expected = gesture
            .borrow_mut()
            .as_mut()
            .filter(|edit| &edit.token == request.token())
            .map_or_else(|| Some(at.revision()), |edit| edit.expected(&at));
        sender
            .send((request.clone(), expected))
            .map_err(|e| SinkError::new(SinkErrorKind::Other, format!("{e:?}")))
    })?;
    let follower = bound.clone();
    let sync: FieldSync = Rc::new(move |value| {
        let value = T::decode(value).map_err(app_error)?;
        if follower.parameter.snapshot().get()?.base == value {
            return Ok(());
        }
        follower.admit(&value)?;
        follower.host.resynchronize(value)
    });
    target
        .owner
        .borrow()
        .watch_field(target.node, &target.path, &sync);
    live.0.push(Box::new(mailbox));
    live.0.push(Box::new(sync));
    Ok(bound)
}
