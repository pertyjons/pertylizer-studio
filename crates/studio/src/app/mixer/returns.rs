//! Add a return with a first effect, or remove one together with the sends to it.
use super::{
    strips::{StripId, all, bus},
    *,
};
use crate::app::{objects::Object, patch::canvas::creation::factory};
use pert_ui::{Icon, Menu, MenuItem};
use perty_files::native_project::NativeServiceError;
use perty_project::{
    authoring::operations::{
        DeleteEntity, DiagnosticCode, NativeNodeFactory as Factory, NodeDraft, ReturnDraft,
    },
    document::{TrackMetadata, TrackPerformanceMix},
    identity::BusId,
    sampling::UnitValue,
    values::{Pan, ProjectColor},
};

/// A return passes only the effect's own sound, because the track already plays dry.
fn wet(kind: &str) -> Result<Factory, Error> {
    Ok(match factory(kind, None)? {
        Factory::Reverb(mut effect) => {
            effect.mix = UnitValue::MAX;
            Factory::Reverb(effect)
        }
        Factory::Delay(mut effect) => {
            effect.mix = UnitValue::MAX;
            Factory::Delay(effect)
        }
        _ => return Err("This effect cannot start a return".into()),
    })
}

pub(in crate::app) fn draft(
    snapshot: &ProjectSnapshot,
    effect: Option<(&str, &str)>,
) -> Result<Op, Error> {
    let title = effect.map_or("Return", |(_, name)| name);
    let taken = |name: &str| {
        (snapshot.document().data().returns.iter()).any(|bus| bus.metadata.name == name)
    };
    let mut name = title.to_owned();
    let mut number = 2_u32;
    while taken(&name) {
        name = format!("{title} {number}");
        number += 1;
    }
    let effects = effect
        .map(|(kind, _)| {
            wet(kind).map(|factory| NodeDraft {
                description: String::new(),
                factory,
            })
        })
        .transpose()?;
    Ok(Op::CreateReturn(ReturnDraft {
        metadata: TrackMetadata {
            name,
            description: String::new(),
            color: ProjectColor::new([139, 119, 201, 255]),
        },
        mix: TrackPerformanceMix {
            volume: UnitValue::MAX,
            pan: Pan::CENTER,
            mute: false,
        },
        effects: effects.into_iter().collect(),
    }))
}

/// Everything that sends to the return stops doing so in the same undo step.
pub(super) fn removal(snapshot: &ProjectSnapshot, id: BusId) -> Result<Vec<Op>, Error> {
    bus(snapshot.document().data(), id)?;
    let mut ops = Vec::new();
    for strip in all(snapshot).filter(|strip| *strip != StripId::Return(id)) {
        let mut sends = strip.sends(snapshot)?;
        let before = sends.len();
        sends.retain(|send| send.target != id);
        if sends.len() != before {
            ops.push(strip.set_sends(sends));
        }
    }
    ops.push(Op::Delete(DeleteEntity::Return(id)));
    Ok(ops)
}

/// Why a return stays. What still points at it is not a send, since those go with it.
pub(super) fn refusal(error: &Error) -> String {
    match error.downcast_ref::<NativeServiceError>() {
        Some(NativeServiceError::IncompleteEdit(diagnostics))
            if (diagnostics.iter()).any(|d| d.code == DiagnosticCode::ReferenceInUse) =>
        {
            "This return is still used by automation, a Mod Grid or a sidechain. Remove that first."
                .to_owned()
        }
        _ => error.to_string(),
    }
}

pub(super) fn tools(ui: &Runtime, session: &Session) -> Result<[Element; 2], RuntimeError> {
    let bank = &session.mixer;
    let items = [
        ("reverb", "Reverb", Some(("reverb", "Reverb"))),
        ("delay", "Delay", Some(("delay", "Delay"))),
        ("empty", "Without effect", None),
    ]
    .map(|(key, title, effect)| {
        let (owner, status) = (session.owner.clone(), bank.status.clone());
        let objects = session.nav.objects.clone();
        let icon = effect.map_or_else(
            || session.nav.icons.mixer.clone(),
            |(kind, _)| session.nav.icons.module(kind),
        );
        MenuItem::new(key, title, move |_| {
            let add = || -> Result<Option<BusId>, Error> {
                let op = draft(&owner.borrow().core.snapshot(), effect)?;
                owner.borrow_mut().apply(op)?;
                let snapshot = owner.borrow().core.snapshot();
                Ok((snapshot.document().data().returns.last()).map(|bus| bus.id))
            };
            match add() {
                Ok(Some(id)) => {
                    let _caption = objects.select(Object::Return(id))?;
                    status.set(String::new())
                }
                Ok(None) => status.set("Return removed".into()),
                Err(error) => status.set(error.to_string()),
            }
        })
        .leading_icon(icon)
    });
    let add = toolbar::explained(
        "add-return",
        Menu::new(ui, "Add return", items.into())?,
        "Add a return that tracks can send to, such as a shared reverb",
    );
    let selected = session.nav.objects.strip()?;
    let enabled = selected.map(|strip| matches!(strip, Some(StripId::Return(_))))?;
    let (owner, status) = (session.owner.clone(), bank.status.clone());
    let remove = toolbar::action(
        "remove-return",
        Icon::Delete,
        "Remove return",
        "Remove the selected return, its effects and the sends to it",
        enabled,
        move |_| {
            let Some(StripId::Return(id)) = selected.get()? else {
                return status.set("Select a return".into());
            };
            let result = removal(&owner.borrow().core.snapshot(), id);
            let result = result.and_then(|ops| owner.borrow_mut().apply_all(AtomicEdit::new(ops)));
            status.set(result.err().map_or_else(String::new, |e| refusal(&e)))
        },
    );
    Ok([add, remove])
}
