//! Editors that show several fields as one picture, such as an envelope's
//! curve or a mixer's faders.
//!
//! An editor reads the same bound parameters as the card's dials, so a dial
//! turned elsewhere moves the picture at once. A gesture previews locally and
//! sends every field it changed when it ends, as one document edit: one
//! revision, and the dials and tree rows follow it.
mod envelope;
mod eq;
mod faders;
mod fm_topology;
pub(crate) mod graph;
pub(super) mod grid;
mod mseg;
mod native;
mod waveform;
pub(super) use faders::unused_inputs;

use super::{
    binding::{Bound, Control, Live, Scalar, Target},
    cell,
};
use crate::components::status::Message;
use crate::{
    document::{Error, app_error},
    song,
};
use pert_ui::{
    Capacity, ChoiceId, Mailbox, Runtime, RuntimeError, UiSender, component::*,
    parameter::ParameterValue,
};
use perty_project::authoring::revision::ExpectedRevision;

/// What a card shows instead of, or beside, some of its fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Grid(grid::Widget),
    Waveform,
    Envelope,
    Eq,
    FmTopology,
    Faders,
    Mseg,
}

/// An editor a type has, and the fields the card no longer draws because the
/// editor shows them. Every field keeps its row in the tree.
pub(super) struct Registered {
    pub kind: Kind,
    /// The field whose group the editor opens.
    pub anchor: &'static str,
    pub hides: fn(&str) -> bool,
}

pub(super) fn registered(variant: &str) -> Vec<Registered> {
    match variant {
        "oscillator" | "lfo" | "sub_oscillator" => vec![Registered {
            kind: Kind::Waveform,
            anchor: "waveform",
            hides: |key| key == "waveform",
        }],
        "envelope" => vec![Registered {
            kind: Kind::Envelope,
            anchor: "attack",
            hides: |_| false,
        }],
        "eq" => vec![Registered {
            kind: Kind::Eq,
            anchor: "output_trim",
            hides: |_| false,
        }],
        "fm_synth" => vec![Registered {
            kind: Kind::FmTopology,
            anchor: "algorithm",
            hides: |_| false,
        }],
        "mixer" => vec![Registered {
            kind: Kind::Faders,
            anchor: "master",
            hides: |key| key == "master" || key.starts_with("input_levels"),
        }],
        "mseg" => vec![Registered {
            kind: Kind::Mseg,
            anchor: "active_count",
            hides: |_| false,
        }],
        _ => Vec::new(),
    }
}

/// One field an editor edits, by its key on the card.
#[derive(Clone)]
pub(super) struct Slot<T: ParameterValue> {
    pub bound: Bound<T>,
    pub path: String,
}

impl<T: Scalar + Clone> Slot<T> {
    /// What the field holds now, including a dial's preview in progress.
    pub fn read(&self, cx: &mut UpdateContext) -> Result<T, RuntimeError> {
        Ok(cx.read_paint(&self.bound.parameter.snapshot())?.effective)
    }
    pub fn write(&self, value: &T) -> Result<(String, String), RuntimeError> {
        Ok((self.path.clone(), value.token().map_err(app_error)?))
    }
}

/// The fields an editor may use, by key.
pub(super) struct Fields<'a>(pub Vec<(&'a str, &'a Control, &'a Target)>);

impl Fields<'_> {
    pub fn number(&self, key: &str) -> Option<Slot<f32>> {
        self.0
            .iter()
            .find(|(k, ..)| *k == key)
            .and_then(|(_, control, target)| match control {
                Control::Dial(bound) => Some(Slot {
                    bound: bound.clone(),
                    path: target.path.clone(),
                }),
                _ => None,
            })
    }
    /// A dial's field as its native type.
    fn typed<N: native::Native>(&self, key: &str) -> Option<native::Typed<N>> {
        self.number(key).map(native::Typed::new)
    }
    pub fn integer(&self, key: &str) -> Option<Slot<i64>> {
        self.0
            .iter()
            .find(|(k, ..)| *k == key)
            .and_then(|(_, control, target)| match control {
                Control::Step(bound) => Some(Slot {
                    bound: bound.clone(),
                    path: target.path.clone(),
                }),
                _ => None,
            })
    }
    pub fn switch(&self, key: &str) -> Option<Slot<bool>> {
        self.0
            .iter()
            .find(|(k, ..)| *k == key)
            .and_then(|(_, control, target)| match control {
                Control::Switch(bound) => Some(Slot {
                    bound: bound.clone(),
                    path: target.path.clone(),
                }),
                _ => None,
            })
    }
    pub fn choice(&self, key: &str) -> Option<Slot<ChoiceId>> {
        self.0
            .iter()
            .find(|(k, ..)| *k == key)
            .and_then(|(_, control, target)| match control {
                Control::Choice { choice, .. } => Some(Slot {
                    bound: choice.clone(),
                    path: target.path.clone(),
                }),
                _ => None,
            })
    }
    fn target(&self) -> Option<&Target> {
        self.0.first().map(|(_, _, target)| *target)
    }
}

type Proposal = (Vec<(String, String)>, ExpectedRevision);

/// Sends a gesture's fields to the document as one edit.
#[derive(Clone)]
pub(super) struct Commit {
    sender: UiSender<Proposal>,
    target: Target,
}

impl Commit {
    /// Controlled text saves already run in the event handler. Canvas gestures
    /// queue the same transaction through the mailbox below.
    pub(in crate::views::module) fn apply(
        at: &Target,
        fields: &[(String, String)],
        expected: ExpectedRevision,
    ) -> Result<(), RuntimeError> {
        match Self::publish(at, fields, expected) {
            Ok(()) => at.status.set(Message::default()),
            Err(error) => at.status.set(Message::error(error)),
        }
    }

    pub(super) fn publish(
        at: &Target,
        fields: &[(String, String)],
        expected: ExpectedRevision,
    ) -> Result<(), Error> {
        at.owner
            .borrow_mut()
            .write_fields_json(expected, at.node, fields)?;
        for (path, _) in fields {
            song::follow_field(&at.owner, at.node, path)?;
        }
        Ok(())
    }

    pub(super) fn new(ui: &mut Runtime, target: &Target, live: &mut Live) -> Result<Self, Error> {
        let at = target.clone();
        let mailbox: Mailbox<Proposal> = ui.mailbox(
            Capacity::new(1)?,
            move |_: &mut Runtime, (fields, expected): Proposal| {
                Self::apply(&at, &fields, expected)
            },
        )?;
        let sender = mailbox.sender();
        live.keep(mailbox);
        Ok(Self {
            sender,
            target: target.clone(),
        })
    }

    /// The document revision a gesture starts from.
    pub fn revision(&self) -> ExpectedRevision {
        self.target.revision()
    }

    /// Sends the fields a gesture begun at `expected` changed; nothing when
    /// none did. A document that has moved on since refuses them, so a
    /// gesture never overwrites an edit made while it was under way.
    pub fn send(
        &self,
        fields: Vec<(String, String)>,
        expected: ExpectedRevision,
    ) -> Result<(), RuntimeError> {
        if fields.is_empty() {
            return Ok(());
        }
        self.sender
            .send((fields, expected))
            .map_err(|e| app_error(format!("{e:?}").into()))
    }
}

/// The editor of `kind`, when the node has every field it needs.
pub(super) fn build(
    ui: &mut Runtime,
    kind: Kind,
    fields: &Fields<'_>,
    columns: usize,
    live: &mut Live,
) -> Result<Option<Element>, Error> {
    let Some(target) = fields.target() else {
        return Ok(None);
    };
    let mut commit = || Commit::new(ui, target, live);
    let (key, help, editor) = match kind {
        Kind::Grid(widget) => return grid::build(ui, widget, fields, columns, live),
        Kind::Waveform => (
            "waveform-editor",
            waveform::HELP,
            waveform::Waveform::new(fields, commit()?).map(|e| Element::new("editor", e)),
        ),
        Kind::Envelope => (
            "envelope-editor",
            envelope::HELP,
            envelope::Envelope::new(fields, commit()?, columns, ui)
                .map(|e| Element::new("editor", e)),
        ),
        Kind::Eq => (
            "eq-editor",
            eq::HELP,
            eq::EqCurve::new(fields, commit()?, columns, ui).map(|e| Element::new("editor", e)),
        ),
        Kind::FmTopology => (
            "fm-topology",
            fm_topology::HELP,
            fm_topology::FmTopologyView::new(fields, columns).map(|e| Element::new("editor", e)),
        ),
        Kind::Faders => ("faders", faders::HELP, faders::bank(fields)?),
        Kind::Mseg => (
            "mseg-editor",
            mseg::HELP,
            mseg::Mseg::new(fields, commit()?, columns, ui).map(|e| Element::new("editor", e)),
        ),
    };
    Ok(editor.map(|editor| Element::new(key, pert_ui::Tooltip::new(editor, help))))
}

/// What inspection and assistive technology learn about an editor.
pub(super) fn details(
    name: &str,
    description: &str,
    value: Option<String>,
    values: &[(&str, String)],
) -> ComponentDetails {
    let mut semantics = Semantics::new(SemanticRole::Group)
        .name(name)
        .description(description);
    if let Some(value) = value {
        semantics = semantics.value(SemanticValue::Text(value));
    }
    ComponentDetails {
        properties: values
            .iter()
            .map(|(key, value)| ((*key).to_owned(), InspectValue::Text(value.clone())))
            .collect(),
        semantics: Some(semantics),
        ..ComponentDetails::default()
    }
}

/// Points as inspection lists them, `x,y` in the editor's own space.
pub(super) fn points(points: &[Point]) -> String {
    points
        .iter()
        .map(|point| format!("{},{}", point.x(), point.y()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// How wide an editor is: the card's columns, which touch.
pub(super) fn width(cx: &MeasureContext<'_>, columns: usize) -> f32 {
    cell::width(cx) * columns.max(2) as f32
}
