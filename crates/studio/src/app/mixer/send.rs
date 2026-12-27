//! Send knobs stage a local value. A publication cancels the gesture even
//! if the route still has the same value at the same address.
use super::*;
use pert_ui::parameter::*;
use perty_project::{authoring::revision::ProjectRevision, identity::BusId, sampling::UnitValue};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Route(pub StripId, pub BusId);

impl Route {
    fn save(self, owner: &SongOwner, revision: ProjectRevision, value: f32) -> Result<(), Error> {
        let s = owner.borrow().core.snapshot();
        if s.revision() != revision {
            return Err("Project changed during send edit".into());
        }
        let Self(strip, target) = self;
        if let Some(reason) = strip.shared_warning(&s)? {
            return Err(reason.into());
        }
        let mut sends = strip.sends(&s)?;
        let send = sends
            .iter_mut()
            .find(|row| row.target == target)
            .ok_or("Send removed")?;
        let level = UnitValue::try_from(value)?;
        if send.level != level {
            send.level = level;
            owner.borrow_mut().apply(strip.set_sends(sends))?;
        }
        Ok(())
    }
}

pub(super) struct SendControl {
    parameter: Parameter<f32>,
    host: Rc<ParameterHost<f32>>,
    _monitor: DeliveryMonitor<f32>,
    _commit: Mailbox<()>,
    revision: Rc<Cell<ProjectRevision>>,
}

impl SendControl {
    pub(super) fn new(
        ui: &mut Runtime,
        owner: &SongOwner,
        route: Route,
        level: UnitValue,
        status: &Signal<String>,
    ) -> Result<Self, Error> {
        let song = owner.borrow();
        let initial = song.core.snapshot().revision();
        let id = song.binding(ParameterId::new(
            u128::from_be_bytes(initial.instance().as_bytes()),
            u128::from(route.0.number()),
            format!("mixer.send.{}", route.1.as_u64()),
        )?)?;
        let (parameter, host) = ui.parameter(id, ParameterSpec::new("Send", 0., 1., 0.5)?)?;
        host.write_base(level.as_normalized().as_f32())?;
        let host = Rc::new(host);
        let revision = Rc::new(Cell::new(initial));
        let queue = Rc::new(Cell::new(None));
        let commit = {
            let (owner, queue, status, host) =
                (owner.clone(), queue.clone(), status.clone(), host.clone());
            ui.mailbox(Capacity::new(1)?, move |_, ()| {
                let Some((at, value)) = queue.take() else {
                    return Ok(());
                };
                if let Err(error) = route.save(&owner, at, value) {
                    let snapshot = owner.borrow().core.snapshot();
                    if let Ok(rows) = route.0.sends(&snapshot)
                        && let Some(row) = rows.iter().find(|r| r.target == route.1)
                    {
                        host.write_base(row.level.as_normalized().as_f32())?;
                    }
                    return status.set(error.to_string());
                }
                status.set(String::new())
            })?
        };
        let sender = commit.sender();
        let current = revision.clone();
        let monitor = host.on_outcome(move |event| {
            if let EditOutcome::Committed { value, .. } = event.outcome
                && queue.replace(Some((current.get(), value))).is_none()
                && let Err(error) = sender.send(())
            {
                queue.take();
                return Err(SinkError::new(SinkErrorKind::Other, format!("{error:?}")));
            }
            Ok(())
        })?;
        Ok(Self {
            parameter,
            host,
            _commit: commit,
            _monitor: monitor,
            revision,
        })
    }

    pub(super) fn retire(&self) -> Result<(), RuntimeError> {
        let held = self.parameter.snapshot().get()?;
        if held.edit_source.is_some() {
            self.host.write_base(held.base)?;
        }
        Ok(())
    }

    pub(super) fn follow(
        &self,
        revision: ProjectRevision,
        level: UnitValue,
    ) -> Result<(), RuntimeError> {
        if self.revision.get() != revision {
            self.host.write_base(level.as_normalized().as_f32())?;
            self.revision.set(revision);
        }
        Ok(())
    }
}

pub(super) fn routes(snapshot: &ProjectSnapshot) -> Result<BTreeMap<Route, UnitValue>, Error> {
    let mut routes = BTreeMap::new();
    for strip in all(snapshot) {
        for send in strip.sends(snapshot)? {
            routes.insert(Route(strip, send.target), send.level);
        }
    }
    Ok(routes)
}

impl Mixer {
    pub(in crate::app) fn send_knob(self: &Rc<Self>, strip: StripId, target: BusId) -> Element {
        let bank = self.clone();
        Dynamic::new(self.send_revision.read_only(), move |_, _| {
            let sends = bank.sends.borrow();
            match sends.get(&Route(strip, target)) {
                Some(control) => Knob::new(control.parameter.clone())
                    .diameter(36.into())
                    .show_value(true)
                    .key("send-level"),
                None => Label::new("Unavailable").key("absent"),
            }
        })
        .key(format!("send-level-{}", target.as_u64()))
    }
}

#[cfg(test)]
mod tests;
