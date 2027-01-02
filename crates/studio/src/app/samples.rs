//! Document-owned sample library and first-match key/velocity maps.
mod analysis;
mod audio;
mod audition;
mod pads;
pub(super) use analysis::Source as AnalysisSource;
mod browser;
mod chart;
mod distribute;
mod draft;
mod fields;
mod keys;

mod library;
mod loops;
mod process;
#[cfg(test)]
mod tests;
mod wave;

use super::{SongOwner, playback, removal};
use crate::components::status::Message;
use crate::components::{status, toolbar};
use crate::document::{Error, app_error};
pub(super) use audio::Preview;
use pert_ui::{
    Icon, RegionLayout, ScrollArea, TextField, ToolEdge, ToolWindow, component::EventContext,
    prelude::*,
};
use perty_core::midi::MidiNote;
use perty_project::{
    assets::{AssetEncoding, CanonicalAsset},
    authoring::{
        operations::ProjectOperation,
        revision::ProjectSnapshot,
        sample_map_editor::{SampleMapAction, SampleMapEditor},
    },
    identity::{SampleId, SampleMapId, SampleZoneId},
    sampling::*,
};
use std::{cell::Cell, rc::Rc};

#[derive(Default, Copy, Clone, PartialEq)]
struct Selection {
    mapping: bool,
    sample: Option<SampleId>,
    map: Option<SampleMapId>,
    zone: Option<SampleZoneId>,
    empty_hit: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct SliceDraft {
    map: SampleMapId,
    original_zone: SampleZone,
    sample_pcm: perty_project::assets::AssetId,
    first_key: MidiNote,
    markers: process::beat_grid::SliceMarkers,
    selected: Option<usize>,
}

impl SliceDraft {
    fn sample(&self) -> SampleId {
        self.original_zone.sample()
    }
    fn zone(&self) -> SampleZoneId {
        self.original_zone.id()
    }
}

pub(super) struct Editor {
    owner: SongOwner,
    nav: super::workspace::Navigation,
    playback: Rc<playback::Controller>,
    browsers: browser::Browsers,
    wave_state: std::cell::RefCell<Option<wave::State>>,
    instrument: ReadSignal<Option<perty_project::identity::InstrumentId>>,
    typing: std::cell::RefCell<super::keyboard::Gesture>,
    cursors: std::cell::RefCell<std::collections::BTreeMap<SampleMapId, audition::Cursor>>,
    draft: std::cell::RefCell<Option<draft::Draft>>,
    slice_division: Cell<process::beat_grid::BeatDivision>,
    slice_draft: Signal<Option<SliceDraft>>,
    selection: Cell<Selection>,
    status: crate::console::EditorStatus,
}

/// What the selected sample or map adds to the toolbar.
#[derive(Default)]
struct Actions {
    controls: Vec<Element>,
    waveform: Vec<Element>,
    /// Opens Analyze with the selection. Without one the toolbar links to the view.
    analyze: Option<Element>,
}

impl Editor {
    pub(super) fn new(
        ui: &Runtime,
        owner: SongOwner,
        nav: super::workspace::Navigation,
        playback: Rc<playback::Controller>,
        instrument: ReadSignal<Option<perty_project::identity::InstrumentId>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            browsers: browser::Browsers::new(ui),
            status: nav.status.sibling(ui),
            wave_state: Default::default(),
            owner,
            nav,
            playback,
            instrument,
            typing: Default::default(),
            cursors: Default::default(),
            draft: Default::default(),
            slice_division: Cell::new(process::beat_grid::BeatDivision::Quarter),
            slice_draft: ui.signal(None),
            selection: Cell::default(),
        })
    }
    pub(super) fn view(self: &Rc<Self>, ui: &Runtime) -> Result<Element, RuntimeError> {
        Ok(Container::new(self.body(ui).map_err(app_error)?).key("samples-host"))
    }
    pub(super) fn refresh(self: &Rc<Self>, ui: &mut Runtime) -> Result<(), Error> {
        let root = self.nav.root.borrow().clone().ok_or("Session closed")?;
        if let Some(host) = ui.find_descendant(&root, "samples-host")? {
            ui.reconcile_children(&host, vec![self.body(ui)?])?;
        }
        Ok(())
    }
    /// Runs an edit, then shows its result or why it was refused.
    fn run(
        self: &Rc<Self>,
        run: impl Fn(&Self, &ProjectSnapshot) -> Result<(), Error> + 'static,
    ) -> impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static {
        self.answer(move |editor, snapshot| Ok(run(editor, snapshot)?))
    }

    /// Like `run`, for an action that says itself how serious a refusal is.
    fn answer(
        self: &Rc<Self>,
        run: impl Fn(&Self, &ProjectSnapshot) -> Result<(), Message> + 'static,
    ) -> impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static {
        let weak = Rc::downgrade(self);
        let run = Rc::new(run);
        move |cx| {
            let weak = weak.clone();
            let run = run.clone();
            cx.defer(move |ui| {
                let Some(editor) = weak.upgrade() else {
                    return Ok(());
                };
                let snapshot = editor.owner.borrow().core.snapshot();
                let selection = editor.selection.get();
                let division = editor.slice_division.get();
                let has_draft = editor.slice_draft.get().ok().flatten().is_some();
                editor.status.set(Message::default())?;
                if let Err(err) = run(&editor, &snapshot) {
                    editor.status.set(err)?;
                }
                // A pad selection, beat-grid division, or slice-draft toggle still refreshes.
                if editor.selection.get() != selection
                    || editor.slice_division.get() != division
                    || editor.slice_draft.get().ok().flatten().is_some() != has_draft
                    || editor.owner.borrow().core.snapshot().revision() != snapshot.revision()
                {
                    editor.refresh(ui).map_err(app_error)?;
                }
                Ok(())
            })?;
            Ok(())
        }
    }
    fn button(
        self: &Rc<Self>,
        key: &str,
        label: impl Into<String>,
        help: impl Into<String>,
        run: impl Fn(&Self, &ProjectSnapshot) -> Result<(), Error> + 'static,
    ) -> Element {
        toolbar::explained(key, Button::new(label.into(), self.run(run)), help.into())
    }
    fn select(
        self: &Rc<Self>,
        key: &str,
        label: impl Into<String>,
        help: impl Into<String>,
        next: Selection,
    ) -> Element {
        self.button(key, label, help, move |editor, _| {
            editor.check_draft()?;
            editor.selection.set(next);
            Ok(())
        })
    }

    /// The button in the header of the sample list or the list of sample maps.
    fn removal(self: &Rc<Self>, state: Selection, mapping: bool) -> Element {
        let (key, name, help, enabled) = if mapping {
            (
                "remove-sample-map",
                "Remove sample map",
                "Remove this sample map from the project. An instrument whose Sampler plays it has to go first",
                state.map.is_some(),
            )
        } else {
            (
                "remove-sample",
                "Remove sample",
                "Remove this sample from the project. Zones that play it have to go first",
                state.sample.is_some(),
            )
        };
        let remove = self.answer(move |editor, snapshot| {
            editor.check_draft()?;
            let op = match (mapping, state.map, state.sample) {
                (true, Some(id), _) => removal::sample_map(snapshot, id)?,
                (false, _, Some(id)) => removal::sample(snapshot, id)?,
                _ => return Err("Select a sample or a sample map first".into()),
            };
            Ok(editor.owner.borrow_mut().apply(op)?)
        });
        toolbar::action(key, Icon::Delete, name, help, enabled, remove)
    }

    fn body(self: &Rc<Self>, ui: &Runtime) -> Result<Element, Error> {
        let snap = self.owner.borrow().core.snapshot();
        let data = &snap.document().data().sampling;
        let mut state = self.selection.get();
        let samples = data.samples();
        let maps = data.maps();
        let sample = samples
            .iter()
            .find(|s| Some(s.id()) == state.sample)
            .or(samples.first());
        let map = maps
            .iter()
            .find(|m| Some(m.id()) == state.map)
            .or_else(|| {
                maps.iter().find(|m| {
                    m.zones()
                        .iter()
                        .any(|z| Some(z.sample()) == sample.map(SampleAsset::id))
                })
            })
            .or(maps.first());
        if sample.is_none() {
            self.wave_state.take();
        }
        state.sample = sample.map(SampleAsset::id);
        if state.map != map.map(SampleMap::id) || state.zone.is_some() {
            state.empty_hit = false;
        }
        state.map = map.map(SampleMap::id);
        let zone = map
            .filter(|_| !state.empty_hit)
            .and_then(|m| {
                m.zones()
                    .iter()
                    .find(|z| Some(z.id()) == state.zone)
                    .or_else(|| m.zones().iter().find(|z| Some(z.sample()) == state.sample))
                    .or(m.zones().first())
            })
            .copied();
        state.zone = zone.map(SampleZone::id);
        if state.zone.is_none() {
            self.clear_removed_draft()?;
        }
        // Invalidate any stale slice-marker draft whose zone or PCM asset changed.
        if let Some(draft) = self.slice_draft.get()? {
            let still_valid = distribute::verify_slice_target(
                &snap,
                draft.map,
                draft.original_zone,
                draft.sample_pcm,
            )
            .is_ok();
            if !still_valid {
                self.slice_draft.set(None)?;
            }
        }
        self.selection.set(state);
        let mut tools = Actions::default();
        let mut properties = Vec::new();
        let center = if state.mapping {
            if let Some(m) = map {
                self.mapping(ui, &snap, m, zone, &mut properties, &mut tools)?
            } else {
                Label::new("Import a WAV to create a sample map.").key("empty-map")
            }
        } else if let Some(s) = sample {
            self.waveform(ui, &snap, s, &mut tools)?
        } else {
            Label::new("Import a WAV or add a test tone to begin.").key("empty-library")
        };
        tools.controls.push(toolbar::action(
            "sample-stop",
            Icon::Stop,
            "Stop",
            "Stop the audition",
            true,
            self.run(|e, _| Ok(e.playback.stop()?)),
        ));
        let tools = toolbar::Tools::default()
            .group([self.import_tool()])
            .group(tools.controls)
            .group(tools.waveform)
            .links([tools.analyze.unwrap_or_else(|| {
                self.nav.link(super::workspace::Editor::Preview(
                    super::preview::Workspace::Analyze,
                ))
            })])
            .build(ui, "sample-tools")?;
        let hint = status::fixed(
            ui,
            if !state.mapping && sample.is_some() {
                "Drag the waveform to select · Drag the overview to pan · Drag the ruler up or down to zoom · Escape cancels"
            } else if state.mapping && map.is_some() {
                "Space to audition · Arrows to select · Page Up / Down to change bank · Apply or revert zone edits before moving"
            } else {
                "Select a sample to see its waveform, or a map to edit its key and velocity zones"
            },
        );
        let layout = self.layout(ui, &snap, center, properties)?;
        Ok(RegionLayout::new()
            .fixed()
            .top(tools)
            .center(layout)
            .bottom(status::line(
                "sample-status",
                &self.status.read_only(),
                &hint,
                self.nav.places(),
            )?)
            .key("samples-body"))
    }
}

fn asset<'a>(snap: &'a ProjectSnapshot, s: &SampleAsset) -> Result<&'a CanonicalAsset, Error> {
    Ok(snap.assets().get(s.pcm(), AssetEncoding::PcmF32LeV1)?)
}
