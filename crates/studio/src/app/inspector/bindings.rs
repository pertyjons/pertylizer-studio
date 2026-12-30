//! Controls over one instrument's settings. A control proposes a value, the
//! project accepts or refuses it, and the control shows what the project holds.
use crate::components::status::Message;
use crate::{
    app::SongOwner,
    document::{Error, app_error},
    song::LiveGesture,
};
use pert_ui::{Capacity, Mailbox, parameter::*, prelude::*};
use perty_project::{
    authoring::{operations::ProjectOperation, parameter_domains::NativeRange},
    document::{InstrumentInstance, ProjectCandidate},
    identity::InstrumentId,
};
use perty_render::owned_patch::jobs::{LiveParameterTarget, ParameterValue as LiveParameterValue};
use std::{cell::Cell, rc::Rc};

pub(super) type Read<T> = fn(&InstrumentInstance) -> T;
pub(super) type Write<T> =
    fn(&ProjectCandidate, &InstrumentInstance, T) -> Result<ProjectOperation, Error>;

/// The instrument that one set of controls edits.
pub(super) struct Edit {
    pub owner: SongOwner,
    pub id: InstrumentId,
    pub status: Signal<Message>,
}

impl Edit {
    fn read<R>(
        &self,
        read: impl FnOnce(&ProjectCandidate, &InstrumentInstance) -> R,
    ) -> Result<R, Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        data.instruments
            .iter()
            .find(|i| i.id == self.id)
            .map(|instance| read(data, instance))
            .ok_or_else(|| "Instrument removed".into())
    }

    /// Commits one setting as one history step. A refusal is shown and
    /// answered with the value the project still holds.
    pub(super) fn save<T>(
        &self,
        read: Read<T>,
        write: Write<T>,
        value: T,
    ) -> Result<Option<T>, Error> {
        let outcome = self
            .read(|data, instance| write(data, instance, value))
            .and_then(|operation| self.owner.borrow_mut().apply(operation?));
        match outcome {
            Ok(()) => {
                self.status.set(Message::default())?;
                Ok(None)
            }
            Err(error) => {
                self.status.set(Message::error(error))?;
                self.read(|_, instance| read(instance)).map(Some)
            }
        }
    }
}

/// Text, a switch or a choice, saved when its control reports a finished edit.
pub(super) struct Setting<T: 'static> {
    pub value: Signal<T>,
    edit: Rc<Edit>,
    read: Read<T>,
    write: Write<T>,
}

impl<T: 'static> Clone for Setting<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            edit: self.edit.clone(),
            read: self.read,
            write: self.write,
        }
    }
}

impl<T: Clone + PartialEq + 'static> Setting<T> {
    pub fn new(
        ui: &Runtime,
        edit: &Rc<Edit>,
        instance: &InstrumentInstance,
        read: Read<T>,
        write: Write<T>,
    ) -> Self {
        Self {
            value: ui.signal(read(instance)),
            edit: edit.clone(),
            read,
            write,
        }
    }

    pub fn save(&self, value: T) -> Result<(), RuntimeError> {
        if let Some(kept) = self
            .edit
            .save(self.read, self.write, value)
            .map_err(app_error)?
        {
            self.value.set(kept)?;
        }
        Ok(())
    }

    fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError> {
        let value = (self.read)(instance);
        if self.value.get()? != value {
            self.value.set(value)?;
        }
        Ok(())
    }
}

/// A numeric control's value family.
pub(super) trait Numeric: ParameterValue + PartialEq {
    /// The control's travel, widened to hold each of `held`.
    fn spec(control: &Control<Self>, held: &[Self]) -> Result<ParameterSpec<Self>, Error>;
}

/// How far a control travels, and the value its reset gesture returns to.
#[derive(Clone, Copy)]
pub(super) struct Control<T> {
    pub name: &'static str,
    pub travel: NativeRange,
    pub reset: T,
}

impl Numeric for f32 {
    fn spec(control: &Control<f32>, held: &[f32]) -> Result<ParameterSpec<f32>, Error> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Recommended travel ends are small exact numbers"
        )]
        let ends = (control.travel.minimum as f32, control.travel.maximum as f32);
        let (low, high) = held
            .iter()
            .fold(ends, |(low, high), held| (low.min(*held), high.max(*held)));
        Ok(ParameterSpec::new(control.name, low, high, control.reset)?)
    }
}

impl Numeric for i64 {
    fn spec(control: &Control<i64>, held: &[i64]) -> Result<ParameterSpec<i64>, Error> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Recommended travel ends are small whole numbers"
        )]
        let ends = (control.travel.minimum as i64, control.travel.maximum as i64);
        let (low, high) = held
            .iter()
            .fold(ends, |(low, high), held| (low.min(*held), high.max(*held)));
        Ok(ParameterSpec::stepped(
            control.name,
            low,
            high,
            control.reset,
        )?)
    }
}

/// A number saved once per gesture, however far the gesture travels.
pub(super) struct Number<T: ParameterValue> {
    pub parameter: Parameter<T>,
    host: Rc<ParameterHost<T>>,
    /// A finished gesture waits for the next flush to reach the project.
    waiting: Rc<Cell<bool>>,
    control: Control<T>,
    read: Read<T>,
    _mailbox: Mailbox<()>,
    _monitor: DeliveryMonitor<T>,
}

struct LivePreview<T> {
    target: LiveParameterTarget,
    convert: fn(&T) -> LiveGesture,
}

impl<T: Numeric> Number<T> {
    pub fn new(
        ui: &mut Runtime,
        edit: &Rc<Edit>,
        instance: &InstrumentInstance,
        control: Control<T>,
        read: Read<T>,
        write: Write<T>,
    ) -> Result<Self, Error> {
        Self::build(ui, edit, instance, control, read, write, None)
    }

    fn build(
        ui: &mut Runtime,
        edit: &Rc<Edit>,
        instance: &InstrumentInstance,
        control: Control<T>,
        read: Read<T>,
        write: Write<T>,
        live_preview: Option<LivePreview<T>>,
    ) -> Result<Self, Error> {
        let id = {
            let song = edit.owner.borrow();
            let session =
                u128::from_be_bytes(song.core.snapshot().revision().instance().as_bytes());
            song.binding(ParameterId::new(
                session,
                u128::from(edit.id.as_u64()),
                format!("instrument.{}", control.name),
            )?)?
        };
        let spec = T::spec(&control, &[read(instance)])?;
        let (parameter, host) = ui.parameter(id, spec)?;
        host.write_base(read(instance))?;
        let host = Rc::new(host);
        let waiting = Rc::new(Cell::new(false));
        let live_sink = live_preview.and_then(|preview| {
            edit.owner
                .borrow()
                .dial_preview
                .clone()
                .map(|sink| (sink, preview.target, preview.convert))
        });
        let committed_token = Rc::new(std::cell::RefCell::new(None::<EditToken>));
        let mailbox = {
            let (shown, host) = (parameter.clone(), host.clone());
            let (edit, waiting) = (edit.clone(), waiting.clone());
            let (live_sink, committed_token) = (live_sink.clone(), committed_token.clone());
            ui.mailbox(Capacity::new(1)?, move |_: &mut Runtime, ()| {
                waiting.set(false);
                let token = committed_token.borrow_mut().take();
                let value = shown.snapshot().get()?.base;
                let held = edit.read(|_, instance| read(instance)).map_err(app_error)?;
                if held == value {
                    if let (Some((sink, target, _)), Some(token)) = (&live_sink, token.as_ref()) {
                        sink(target, token, LiveGesture::End);
                    }
                    return Ok(());
                }
                let kept = edit.save(read, write, value).map_err(app_error)?;
                if let (Some((sink, target, _)), Some(token)) = (&live_sink, token.as_ref()) {
                    sink(target, token, LiveGesture::End);
                }
                match kept {
                    Some(kept) => host.write_base(kept),
                    None => Ok(()),
                }
            })?
        };
        // A sink may not write bindings, so the mailbox makes the edit.
        let sender = mailbox.sender();
        let pending = waiting.clone();
        let outcome_sink = live_sink.clone();
        let monitor = host.on_outcome(move |event| {
            if matches!(event.outcome, EditOutcome::Committed { .. }) {
                *committed_token.borrow_mut() = Some(event.token.clone());
                if !pending.replace(true) {
                    sender
                        .send(())
                        .map_err(|e| SinkError::new(SinkErrorKind::Other, format!("{e:?}")))?;
                }
            } else if let Some((sink, target, _)) = &outcome_sink {
                sink(target, &event.token, LiveGesture::End);
            }
            Ok(())
        })?;
        // Register preview after outcome so `pert_ui` guarantees every preview has an outcome sink.
        if let Some((sink, target, convert)) = live_sink {
            host.on_preview(move |event| {
                sink(&target, &event.token, convert(&event.value));
                Ok(())
            })?;
        }
        Ok(Self {
            parameter,
            host,
            waiting,
            control,
            read,
            _mailbox: mailbox,
            _monitor: monitor,
        })
    }

    fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError> {
        let value = (self.read)(instance);
        if self.waiting.get() || self.parameter.snapshot().get()?.base == value {
            return Ok(());
        }
        if self.parameter.spec()?.validate(&value).is_err() {
            // A specification must also hold the value shown until the write.
            let shown = self.parameter.snapshot().get()?.base;
            let wide = T::spec(&self.control, &[shown, value.clone()]).map_err(app_error)?;
            self.host.replace_spec(wide)?;
        }
        self.host.write_base(value)
    }
}

impl Number<f32> {
    pub fn new_live(
        ui: &mut Runtime,
        edit: &Rc<Edit>,
        instance: &InstrumentInstance,
        control: Control<f32>,
        read: Read<f32>,
        write: Write<f32>,
        target: LiveParameterTarget,
    ) -> Result<Self, Error> {
        let convert: fn(&f32) -> LiveGesture = |value| {
            LiveParameterValue::new(*value).map_or(LiveGesture::Invalid, LiveGesture::Preview)
        };
        Self::build(
            ui,
            edit,
            instance,
            control,
            read,
            write,
            Some(LivePreview { target, convert }),
        )
    }
}

/// Something that shows a setting and can be brought to the project's value.
pub(super) trait Follow {
    fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError>;
}
impl<T: Clone + PartialEq + 'static> Follow for Setting<T> {
    fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError> {
        Self::follow(self, instance)
    }
}
impl<T: Numeric> Follow for Number<T> {
    fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError> {
        Self::follow(self, instance)
    }
}
