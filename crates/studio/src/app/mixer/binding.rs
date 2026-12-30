//! Preview gestures on the live renderer and publish one native edit on release.
use super::*;
use crate::components::status::Message;
use crate::song::LiveGesture;
use pert_ui::parameter::*;
use perty_core::units::Gain;
use perty_project::{
    authoring::operations::RoutingEdit,
    identity::BusId,
    sampling::UnitValue,
    timeline::MixParameter,
    values::{LinearGain, Pan},
};
use perty_render::owned_patch::jobs::{LiveParameterTarget, ParameterValue as LiveValue};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    Volume(StripId, UnitValue),
    Pan(StripId, Pan),
    Master(BusId, LinearGain),
}

impl Field {
    fn target(self) -> LiveParameterTarget {
        match self {
            Self::Volume(strip, _) => Self::mix_target(strip, MixParameter::Volume),
            Self::Pan(strip, _) => Self::mix_target(strip, MixParameter::Pan),
            Self::Master(bus, _) => LiveParameterTarget::MasterVolume { bus },
        }
    }

    fn mix_target(strip: StripId, parameter: MixParameter) -> LiveParameterTarget {
        match strip {
            StripId::Track(track) => LiveParameterTarget::TrackMix { track, parameter },
            StripId::Return(bus) => LiveParameterTarget::ReturnMix { bus, parameter },
        }
    }

    fn as_widget_value(self) -> f32 {
        match self {
            Self::Volume(_, v) => v.as_normalized().as_f32(),
            Self::Pan(_, v) => v.as_f32(),
            Self::Master(_, v) => v.as_gain().as_f32(),
        }
    }

    fn with_widget_value(self, value: f32) -> Result<Self, Error> {
        Ok(match self {
            Self::Volume(id, _) => Self::Volume(id, UnitValue::try_from(value)?),
            Self::Pan(id, _) => Self::Pan(id, Pan::try_from(value)?),
            Self::Master(id, _) => Self::Master(id, LinearGain::try_from(Gain::new(value)?)?),
        })
    }

    fn read(self, snapshot: &ProjectSnapshot) -> Result<Self, Error> {
        match self {
            Self::Volume(id, _) => Ok(Self::Volume(id, id.mix(snapshot)?.volume)),
            Self::Pan(id, _) => Ok(Self::Pan(id, id.mix(snapshot)?.pan)),
            Self::Master(id, _) => {
                let master = &snapshot.document().data().master;
                if master.id != id {
                    return Err("Master bus removed".into());
                }
                Ok(Self::Master(id, master.volume))
            }
        }
    }

    fn save(self, owner: &SongOwner) -> Result<(), Error> {
        let snapshot = owner.borrow().core.snapshot();
        if self.read(&snapshot)? == self {
            return Ok(());
        }
        let op = match self {
            Self::Master(master, volume) => {
                Op::Routing(RoutingEdit::SetMasterVolume { master, volume })
            }
            Self::Volume(id, volume) => {
                let mut mix = id.mix(&snapshot)?.clone();
                mix.volume = volume;
                id.set_mix(mix)
            }
            Self::Pan(id, pan) => {
                let mut mix = id.mix(&snapshot)?.clone();
                mix.pan = pan;
                id.set_mix(mix)
            }
        };
        owner.borrow_mut().apply(op)
    }
}

// One wakeup per input batch. Store the accepted widget value with its
// token so an unrelated document publication cannot replace it before flush.
struct Pending {
    token: EditToken,
    value: f32,
}

pub(super) struct Binding {
    pub parameter: Parameter<f32>,
    host: Rc<ParameterHost<f32>>,
    _monitor: DeliveryMonitor<f32>,
    _commit: Mailbox<()>,
    pending: Rc<RefCell<Option<Pending>>>,
}

impl Binding {
    pub fn new(
        ui: &mut Runtime,
        owner: &SongOwner,
        field: Field,
        status: &Signal<Message>,
    ) -> Result<Self, Error> {
        let song = owner.borrow();
        let snapshot = song.core.snapshot();
        let value = field.as_widget_value();
        let (id, name, low, high, reset) = match field {
            Field::Volume(id, _) => (id.number(), "Volume", 0., 1., 0.5),
            Field::Pan(id, _) => (id.number(), "Pan", -1., 1., 0.),
            Field::Master(id, _) => (id.as_u64(), "Master", 0., value.max(2.), 1.),
        };
        let session = u128::from_be_bytes(snapshot.revision().instance().as_bytes());
        let id = song.binding(ParameterId::new(
            session,
            u128::from(id),
            format!("mixer.{name}"),
        )?)?;
        let (parameter, host) = ui.parameter(id, ParameterSpec::new(name, low, high, reset)?)?;
        host.write_base(value)?;
        let host = Rc::new(host);
        let sink = song.dial_preview.clone();
        let pending = Rc::new(RefCell::new(None::<Pending>));
        let commit = {
            let (owner, host, status, sink, pending) = (
                owner.clone(),
                host.clone(),
                status.clone(),
                sink.clone(),
                pending.clone(),
            );
            let shown = parameter.clone();
            ui.mailbox(Capacity::new(1)?, move |_, ()| {
                let Some(edit) = pending.take() else {
                    return Ok(());
                };
                let result = field
                    .with_widget_value(edit.value)
                    .and_then(|next| next.save(&owner));
                if let Some(sink) = &sink {
                    sink(&field.target(), &edit.token, LiveGesture::End);
                }
                if let Err(error) = result {
                    // Removing the strip can precede this flush. There is then no
                    // saved value to restore. The master belongs to the mounted
                    // document and is rebound when a new document is opened.
                    let message = match field.read(&owner.borrow().core.snapshot()) {
                        Ok(held) => match Self::sync(&shown, &host, held) {
                            Ok(()) => error.to_string(),
                            Err(reset) => format!("{error} · Control reset failed: {reset}"),
                        },
                        Err(reason) => format!("{error} · Control unavailable: {reason}"),
                    };
                    return status.set(Message::error(message));
                }
                status.set(Message::default())
            })?
        };
        let sender = commit.sender();
        let end = sink.clone();
        let queue = pending.clone();
        let monitor = host.on_outcome(move |event| {
            let finish = |token: &EditToken| {
                if let Some(sink) = &end {
                    sink(&field.target(), token, LiveGesture::End);
                }
            };
            if let EditOutcome::Committed { value, .. } = event.outcome {
                if let Some(previous) = queue.replace(Some(Pending {
                    token: event.token.clone(),
                    value,
                })) {
                    finish(&previous.token);
                } else if let Err(error) = sender.send(()) {
                    queue.take();
                    finish(&event.token);
                    return Err(SinkError::new(SinkErrorKind::Other, format!("{error:?}")));
                }
            } else {
                finish(&event.token);
            }
            Ok(())
        })?;
        if let Some(sink) = sink {
            host.on_preview(move |event| {
                sink(
                    &field.target(),
                    &event.token,
                    LiveValue::new(event.value).map_or(LiveGesture::Invalid, LiveGesture::Preview),
                );
                Ok(())
            })?;
        }
        Ok(Self {
            parameter,
            host,
            _monitor: monitor,
            _commit: commit,
            pending,
        })
    }

    pub fn follow(&self, field: Field) -> Result<(), RuntimeError> {
        if self.pending.borrow().is_some() {
            return Ok(());
        }
        Self::sync(&self.parameter, &self.host, field)
    }
    fn sync(
        parameter: &Parameter<f32>,
        host: &ParameterHost<f32>,
        field: Field,
    ) -> Result<(), RuntimeError> {
        let value = field.as_widget_value();
        if parameter.snapshot().get()?.base == value {
            return Ok(());
        }
        let spec = parameter.spec()?;
        if spec.validate(&value).is_err() {
            host.replace_spec(ParameterSpec::new(
                spec.name(),
                spec.minimum().min(value),
                spec.maximum().max(value),
                spec.default_value(),
            )?)?;
        }
        host.write_base(value)
    }
}

#[cfg(test)]
mod tests;
