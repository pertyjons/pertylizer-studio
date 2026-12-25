use super::*;
use crate::views::module::{ModuleSpec, project_parameters};
use perty_project::{
    authoring::{
        operations::HistoryDirection, parameter_fields::grid::GridSource,
        presentation::note_grid::creation_presets, save::prepare_fresh_project_root,
    },
    document::{AudioTap, AudioTapOwner, TapPosition},
    identity::ProjectNamespace,
    mod_grid::*,
    note_grid::{NoteGrid, NoteGridConfig, NoteGridNode, NoteGridOutput},
    sampling::UnitValue,
    timeline::RelativeTarget,
};

fn song() -> Result<Song, Error> {
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes(*b"Studio Test Grid"))?;
    let mut nodes = Vec::new();
    for config in creation_presets()? {
        nodes.push(NoteGridNode {
            id: root.allocation.allocate()?,
            description: String::new(),
            config,
        });
    }
    root.candidate.note_graphs.push(NoteGrid {
        id: root.allocation.allocate()?,
        name: "Notes".into(),
        description: String::new(),
        color: None,
        nodes,
        edges: vec![],
        output: NoteGridOutput::Source,
    });
    let lab = Song::connection_lab()?;
    let snapshot = lab.core.snapshot();
    let amp = snapshot
        .document()
        .data()
        .dsp_nodes()
        .find(|node| {
            matches!(
                node.definition,
                perty_project::graph::NodeDefinition::Amplifier(_)
            )
        })
        .ok_or("Missing amplifier")?;
    let mut nodes = Vec::new();
    for config in [
        ModGridConfig::Macro {
            name: "Mix".into(),
            value: UnitValue::try_from(0.5)?,
        },
        ModGridConfig::Transport {
            source: ModTransportSource::Tempo,
        },
        ModGridConfig::MidiCc {
            version: ModMidiCcVersion,
            cc: perty_core::MidiCcNumber::MOD_WHEEL,
            channel: ModMidiChannelSelection::Omni {},
        },
        ModGridConfig::AudioTap {
            source: ModGridAudioTap::Point(AudioTap {
                owner: AudioTapOwner::Bus(root.candidate.master.id),
                position: TapPosition::PostEffects,
            }),
        },
        ModGridConfig::Target {
            target: ModGridTarget::Relative(RelativeTarget::ThisTrackPitch),
            amount: TargetRelativeDepth::try_from(1.0)?,
            combine: ModCombine::Add,
        },
        ModGridConfig::Module {
            definition: Box::new(amp.definition.clone()),
            seed: None,
        },
    ] {
        nodes.push(ModGridNode {
            id: root.allocation.allocate()?,
            description: String::new(),
            config,
        });
    }
    root.candidate.mod_grids.push(
        ModGridCandidate {
            version: ModGridVersion,
            id: root.allocation.allocate()?,
            name: "Controls".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Track,
            assigned_tracks: vec![],
            nodes,
            edges: vec![],
        }
        .try_into()?,
    );
    root.candidate.allocation = root.allocation.candidate_snapshot(&root.authority)?;
    Song::of(root.candidate)
}

#[test]
fn all_grid_types_bind_cards_tree_ports_and_inspector() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    let data = snapshot.document().data();
    let mut ui = crate::test_runtime();
    let mut live = Live::default();
    let mut count = 0;
    for (id, source) in data.note_graphs[0]
        .nodes
        .iter()
        .map(|n| (n.id, GridSource::Note(&n.config)))
        .chain(
            data.mod_grids[0]
                .data()
                .nodes
                .iter()
                .map(|n| (n.id, GridSource::Mod(&n.config))),
        )
    {
        let spec = ModuleSpec::grid(id, source)?;
        let name = spec.kind.info.ok_or("Missing grid metadata")?.name;
        assert!(!spec.kind.sockets()?.is_empty(), "{name}");
        assert!(spec.kind.port_details().is_some());
        let values = owner.borrow().module_values(id)?;
        let mut paths = BTreeSet::new();
        for group in &spec.groups {
            for field in group.fields.as_ref().map_err(ToString::to_string)? {
                assert!(paths.insert(field.path.clone()));
                assert_eq!(field.value, values[&field.path]);
                assert!(
                    owner
                        .borrow()
                        .accepts_module_field(id, &field.path, &field.reset.to_string()),
                    "{name} {}",
                    field.path
                );
            }
        }
        assert_eq!(values.len(), paths.len());
        assert_eq!(
            ModuleSpec::grid(id, source)?.field_details().len(),
            paths.len()
        );
        let _mounted = mount_spec(&owner, ModuleSpec::grid(id, source)?)?;
        let card = panel(
            &mut ui,
            &owner,
            spec,
            name,
            Links::default(),
            None,
            &mut live,
        )?;
        assert_eq!(card.fields.len(), paths.len(), "{name}");
        count += 1;
    }
    assert_eq!(count, 18);
    let _tree = project_parameters(&mut ui, &owner, &mut live)?;
    Ok(())
}

#[test]
fn grid_edits_validate_preserve_siblings_and_follow_history() -> Result<(), Error> {
    let mut song = song()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let note = data.note_graphs[0]
        .nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::ProbabilityGate { .. }))
        .ok_or("Missing probability")?
        .id;
    let grid = data.mod_grids[0].data();
    let control = grid.nodes[0].id;
    let hosted = grid.nodes[5].id;
    let seed = serde_json::to_string(&ModModuleSeed::new(u64::MAX))?;
    for (id, path, value) in [
        (note, "/seed", seed.as_str()),
        (note, "/probability", "0.125"),
        (control, "/value", "0.25"),
        (hosted, "/grid_seed", &seed),
        (hosted, "/pan", "0.5"),
    ] {
        let revision = song.core.snapshot().revision().expected();
        song.write_module_field(revision, id, path, value)?;
        assert!(song.write_module_field(revision, id, path, value).is_err());
        assert_eq!(
            song.module_values(id)?[path],
            serde_json::from_str::<Value>(value)?
        );
        song.core.change_history(
            song.core.snapshot().revision().expected(),
            HistoryDirection::Undo,
        )?;
        assert_ne!(
            song.module_values(id)?[path],
            serde_json::from_str::<Value>(value)?
        );
        song.core.change_history(
            song.core.snapshot().revision().expected(),
            HistoryDirection::Redo,
        )?;
        assert_eq!(
            song.module_values(id)?[path],
            serde_json::from_str::<Value>(value)?
        );
    }
    assert_eq!(song.module_values(note)?["/seed"].to_string(), seed);
    assert_eq!(song.module_values(hosted)?["/grid_seed"].to_string(), seed);
    let revision = song.core.snapshot().revision().expected();
    for (id, path, value) in [
        (note, "/probability", "-1"),
        (control, "/value", "1.1"),
        (control, "/value/x", "0"),
        (hosted, "/definition", "null"),
        (grid.nodes[2].id, "/version", "1"),
    ] {
        assert!(!song.accepts_module_field(id, path, value));
        assert!(song.write_module_field(revision, id, path, value).is_err());
        assert_eq!(song.core.snapshot().revision().expected(), revision);
    }
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("grids.ptz.zip");
    assert!(matches!(
        song.save_native(&path)?,
        crate::song::SaveOutcome::Durable
    ));
    let reopened = Song::open_native(&path)?;
    assert_eq!(
        song.core.snapshot().document(),
        reopened.core.snapshot().document()
    );
    Ok(())
}

#[test]
fn grid_knobs_share_patch_edit_reset_and_follow_behavior() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    let data = snapshot.document().data();
    let note = data.note_graphs[0]
        .nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::ProbabilityGate { .. }))
        .ok_or("Missing gate")?;
    let control = &data.mod_grids[0].data().nodes[0];
    for (id, source, key) in [
        (note.id, GridSource::Note(&note.config), "probability"),
        (control.id, GridSource::Mod(&control.config), "value"),
    ] {
        let spec = ModuleSpec::grid(id, source)?;
        let reset = spec.groups[0]
            .fields
            .as_ref()
            .map_err(ToString::to_string)?
            .iter()
            .find(|f| f.key() == key)
            .ok_or("Missing dial")?
            .reset
            .clone();
        let mut mounted = mount_spec(&owner, spec)?;
        let path = format!("/{key}");
        mounted.enter("content", key, "25")?;
        assert_eq!(owner.borrow().module_values(id)?[&path], json!(0.25));
        assert_eq!(mounted.text("content", key)?, mounted.text("tree", key)?);
        mounted.enter("tree", key, "75")?;
        assert_eq!(owner.borrow().module_values(id)?[&path], json!(0.75));
        let knob = mounted.part("content", key, "knob")?;
        mounted.ui.focus(&knob)?;
        Driver::new(&mut mounted.ui)
            .key(KeyCode::Backspace)
            .map_err(|e| e.to_string())?;
        assert_eq!(owner.borrow().module_values(id)?[&path], reset);
    }
    Ok(())
}

#[test]
fn grid_special_editors_follow_the_native_fields() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    for node in &snapshot.document().data().note_graphs[0].nodes {
        let mut mounted = mount_spec(
            &owner,
            ModuleSpec::grid(node.id, GridSource::Note(&node.config))?,
        )?;
        let key = match node.config {
            NoteGridConfig::ScaleQuantize { .. } => "tone-2",
            NoteGridConfig::StepLfo { .. } => "steps-editor",
            NoteGridConfig::Chord { .. } => "intervals-editor",
            NoteGridConfig::Arpeggiator(_) => "rate-editor",
            NoteGridConfig::Script { .. } => "source-editor",
            _ => continue,
        };
        let widget = mounted
            .ui
            .find_descendant(&mounted.root, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        if key == "tone-2" {
            let value = owner.borrow().module_values(node.id)?["/mask"]
                .as_i64()
                .ok_or("mask")?;
            mounted.ui.focus(&widget)?;
            Driver::new(&mut mounted.ui)
                .key(KeyCode::Space)
                .map_err(|e| e.to_string())?;
            assert_eq!(
                owner.borrow().module_values(node.id)?["/mask"],
                json!(value ^ 4)
            );
        }
        if key == "steps-editor" {
            let editor = mounted
                .ui
                .find_descendant(&widget, "sequence")?
                .ok_or("step entry")?;
            mounted.enter_value(&editor, "0.125, 0.75")?;
            let steps = json!([0.125, 0.75]);
            assert_eq!(owner.borrow().module_values(node.id)?["/steps"], steps);
            let editor = mounted
                .ui
                .find_descendant(&widget, "sequence")?
                .ok_or("step entry")?;
            mounted.enter_value(&editor, "0.25, 2")?;
            assert_eq!(owner.borrow().module_values(node.id)?["/steps"], steps);
        }
    }
    Ok(())
}

mod editors;
mod writes;
