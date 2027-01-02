//! The one path between a control and the document. A control proposes a
//! value, the document accepts or refuses it, and every other control on the
//! same field follows.
mod control;
mod gesture;
mod scalar;
use super::field::{Field, Kind, Travel};
use crate::components::status::Message;
use crate::{
    document::{Error, app_error},
    song::{self, FieldSync, Song},
};
pub(super) use control::{Control, control};
use gesture::{Preview, bind_with_preview};
use pert_ui::{Capacity, Mailbox, parameter::*, prelude::*};
use perty_project::authoring::parameter_domains::DialCurve;
use perty_project::{authoring::revision::ExpectedRevision, identity::NodeId};
pub(super) use scalar::Scalar;
use serde_json::Value;
use std::{any::Any, cell::RefCell, rc::Rc};

/// Keeps a card's bindings alive with the canvas that shows them.
#[derive(Default)]
pub(crate) struct Live(Vec<Box<dyn Any>>);

impl Live {
    pub(crate) fn keep(&mut self, value: impl Any) {
        self.0.push(Box::new(value));
    }
}

/// The address a binding edits.
#[derive(Clone)]
pub(super) struct Target {
    pub owner: Rc<RefCell<Song>>,
    pub node: NodeId,
    pub path: String,
    pub status: crate::console::EditorStatus,
    pub mixer: Option<crate::views::outline::MixerLink>,
}

impl Target {
    /// Whether the document's type for this field takes the token.
    pub fn accepts(&self, token: &str) -> bool {
        self.owner
            .borrow()
            .accepts_module_field(self.node, &self.path, token)
    }

    /// Commits a native token and brings the field's other controls with it.
    pub fn write(&self, expected: ExpectedRevision, token: &str) -> Result<(), Error> {
        let written = self
            .owner
            .borrow_mut()
            .write_module_field(expected, self.node, &self.path, token);
        match written {
            Ok(_) => Ok(self.status.set(Message::default())?),
            Err(error) => {
                self.status.set(Message::error(&error))?;
                Err(error)
            }
        }
    }

    pub fn revision(&self) -> ExpectedRevision {
        self.owner.borrow().core.snapshot().revision().expected()
    }
}

/// A bound control value and the host that decides what it may become.
pub(super) struct Bound<T: ParameterValue> {
    pub parameter: Parameter<T>,
    pub host: Rc<RemoteHost<T>>,
    /// The specification the control was built with. Widening starts from it,
    /// so values the field has left do not accumulate.
    base: Rc<ParameterSpec<T>>,
    inline_revision: Rc<std::cell::Cell<Option<Revision>>>,
}
impl<T: ParameterValue> Clone for Bound<T> {
    fn clone(&self) -> Self {
        Self {
            parameter: self.parameter.clone(),
            host: self.host.clone(),
            base: self.base.clone(),
            inline_revision: self.inline_revision.clone(),
        }
    }
}
impl<T: Scalar> Bound<T> {
    /// Inline fields require the replacement to include the entire current
    /// range. Check native validity before touching the shared specification.
    pub fn request_range(&self, target: &Target, value: T) -> Result<(), RuntimeError> {
        if target.accepts(&value.token().map_err(app_error)?) {
            let spec = T::widen(&self.parameter.spec()?, &value)?;
            self.host.local_host().replace_spec(spec)?;
            self.inline_revision
                .set(Some(self.parameter.snapshot().get()?.revision));
        }
        Ok(())
    }

    // Only the inline editor needs the union of old and proposed bounds.
    // Once its request settles, retain the original range and the actual value.
    fn finish_range(&self, revision: Revision) -> Result<(), RuntimeError> {
        if self.inline_revision.take() == Some(revision) {
            let value = self.parameter.snapshot().get()?.base;
            let spec = if self.base.validate(&value).is_ok() {
                (*self.base).clone()
            } else {
                T::widen(&self.base, &value)?
            };
            if spec != self.parameter.spec()? {
                self.host.local_host().replace_spec(spec)?;
            }
        }
        Ok(())
    }

    /// Lets the control hold `value` when its present specification refuses it.
    /// The result holds the original specification, the shown value and
    /// `value`, so at most one value the field has left lingers. Narrowing
    /// later would cancel an edit in progress.
    pub fn admit(&self, value: &T) -> Result<(), RuntimeError> {
        let present = self.parameter.spec()?;
        if present.validate(value).is_ok() {
            return Ok(());
        }
        let shown = self.parameter.snapshot().get()?.base;
        let mut spec = (*self.base).clone();
        for value in [&shown, value] {
            if spec.validate(value).is_err() {
                spec = T::widen(&spec, value)?;
            }
        }
        self.host.local_host().replace_spec(spec)
    }
}

/// `suffix` tells apart two controls that edit one field.
pub(super) fn bind<T: Scalar>(
    ui: &mut Runtime,
    target: &Target,
    suffix: &str,
    spec: ParameterSpec<T>,
    initial: T,
    live: &mut Live,
) -> Result<Bound<T>, Error> {
    bind_with_preview(ui, target, suffix, spec, initial, live, None)
}

/// Keeps a follower without a parameter family alive.
pub(super) fn follow(target: &Target, sync: FieldSync, live: &mut Live) {
    target
        .owner
        .borrow()
        .watch_field(target.node, &target.path, &sync);
    live.0.push(Box::new(sync));
}
