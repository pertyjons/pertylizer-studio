use super::*;
use pert_ui::testing::Driver;
use perty_engine::plan::VoiceInstanceIndex;
use perty_project::identity::{BusId, NodeId};

struct Fixture {
    ui: Runtime,
    editor: Editor,
    channel: ObservationTarget,
    voices: [ObservationTarget; 2],
    master: ObservationTarget,
    /// The row of the instrument.
    instrument: String,
}

/// An instrument with two voices, a return, a scope and the master.
fn fixture() -> Result<(Fixture, Arc<[Source]>), Error> {
    let ui = crate::test_runtime();
    let (editor, _input) = Editor::new(&ui, &crate::console::Console::new(&ui))?;
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    editor.changed(&snapshot)?;
    let data = snapshot.document().data();
    let (instrument, channel) = (data.instruments[0].id, data.instruments[0].channel.id);
    let voices = [0, 1].map(|at| ObservationTarget::InstrumentVoiceOutput {
        instrument,
        instance: VoiceInstanceIndex::new(at),
    });
    let channel = ObservationTarget::InstrumentChannel { channel };
    let master = ObservationTarget::MasterBus {
        bus: data.master.id,
    };
    let source = |target: &ObservationTarget, label: &str, owner: Option<&str>| Source {
        target: target.clone(),
        name: format!("Long {label}"),
        label: label.into(),
        owner: owner.map(str::to_owned),
    };
    let scope = ObservationTarget::ObserverNode {
        node: NodeId::try_from(900)?,
    };
    let bus = ObservationTarget::ReturnBus {
        bus: BusId::try_from(901)?,
    };
    let sources = [
        source(&scope, "Scope 900", None),
        source(&channel, "Bass", None),
        source(&voices[0], "Voice 1", Some("Bass")),
        source(&voices[1], "Voice 2", Some("Bass")),
        source(&bus, "Echo", None),
        source(&master, "Master", None),
    ];
    let fixture = Fixture {
        ui,
        editor,
        channel,
        voices,
        master,
        instrument: instrument_key(instrument),
    };
    Ok((fixture, sources.into()))
}

impl Fixture {
    fn show(
        &self,
        sources: &Arc<[Source]>,
        listening: Option<&ObservationTarget>,
    ) -> Result<(), RuntimeError> {
        self.editor.sources.show(&View {
            sources: sources.clone(),
            listening: listening.cloned(),
            ..View::default()
        })
    }

    fn rows(&self) -> Rows {
        self.editor.sources.0.rows.borrow().clone()
    }

    /// The labels under a row.
    fn labels(&self, parent: Option<&str>) -> Vec<String> {
        let rows = self.rows();
        let keys = rows.under(parent);
        keys.iter().filter_map(|key| rows.text(key)).collect()
    }

    fn expanded(&self, key: &str) -> Result<bool, RuntimeError> {
        self.editor.sources.0.tree.is_expanded(key)
    }

    fn active(&self) -> Result<Option<String>, RuntimeError> {
        self.editor.sources.0.tree.selection().active().get()
    }
}

#[test]
fn voices_are_under_their_instrument_and_empty_groups_are_left_out() -> Result<(), Error> {
    let (fixture, sources) = fixture()?;
    fixture.show(&sources, Some(&fixture.master))?;
    assert_eq!(
        fixture.labels(None),
        ["Master", "Instruments", "Returns", "Monitors"]
    );
    assert_eq!(fixture.labels(Some("group-Instruments")), ["Bass"]);
    assert_eq!(
        fixture.labels(Some(&fixture.instrument)),
        ["Voice 1", "Voice 2"]
    );
    assert_eq!(fixture.labels(Some("group-Returns")), ["Echo"]);
    assert_eq!(fixture.labels(Some("group-Monitors")), ["Scope 900"]);
    // The row of the instrument is its channel.
    let rows = fixture.rows();
    let row = rows.find(&fixture.instrument).ok_or("instrument")?;
    assert_eq!(row.target.as_ref(), Some(&fixture.channel));
    // Without a channel the voices still have an instrument to be under.
    fixture.show(&sources[2..4].into(), None)?;
    assert_eq!(fixture.labels(None), ["Instruments"]);
    assert_eq!(fixture.labels(Some("group-Instruments")), ["Bass"]);
    let rows = fixture.rows();
    let row = rows.find(&fixture.instrument).ok_or("instrument")?;
    assert!(row.target.is_none());
    Ok(())
}

#[test]
fn only_a_new_source_unfolds_its_place_and_moves_the_selection() -> Result<(), Error> {
    let (fixture, sources) = fixture()?;
    fixture.show(&sources, Some(&fixture.master))?;
    assert!(fixture.expanded("group-Instruments")?);
    assert!(!fixture.expanded(&fixture.instrument)?);
    fixture.show(&sources, Some(&fixture.voices[1]))?;
    assert!(fixture.expanded(&fixture.instrument)?);
    let voice = fixture.editor.sources.key(&fixture.voices[1]);
    assert_eq!(fixture.active()?, Some(voice));
    // What the user folds stays so while the same source plays, also in the next playback.
    let tree = &fixture.editor.sources.0.tree;
    tree.set_expanded(&fixture.instrument, false)?;
    let again: Arc<[Source]> = sources.to_vec().into();
    for given in [&sources, &again] {
        fixture.show(given, Some(&fixture.voices[1]))?;
        assert!(!fixture.expanded(&fixture.instrument)?);
    }
    Ok(())
}

#[test]
fn a_voice_chosen_before_playback_is_unfolded_when_it_gets_a_row() -> Result<(), Error> {
    let (fixture, sources) = fixture()?;
    fixture.show(&Arc::default(), Some(&fixture.voices[0]))?;
    assert!(!fixture.expanded(&fixture.instrument)?);
    fixture.show(&sources, Some(&fixture.voices[0]))?;
    assert!(fixture.expanded(&fixture.instrument)?);
    let voice = fixture.editor.sources.key(&fixture.voices[0]);
    assert_eq!(fixture.active()?, Some(voice));
    Ok(())
}

#[test]
fn a_press_on_a_row_chooses_its_source_and_a_group_chooses_none() -> Result<(), Error> {
    let (mut fixture, sources) = fixture()?;
    let icons = crate::icons::Icons::register(&fixture.ui)?;
    fixture
        .ui
        .set_viewport(pert_ui::Viewport::new(300., 500., 1.)?)?;
    let frame = fixture.ui.signal(Frame(Arc::new(View {
        sources: sources.clone(),
        ..View::default()
    })));
    fixture.show(&sources, None)?;
    let tree = fixture.editor.source_tree(&frame.read_only(), &icons)?;
    let root = fixture.ui.mount_tree(tree)?;
    Driver::new(&mut fixture.ui).settle()?;
    let tree = (fixture.ui.find_descendant(&root, "source-tree")?).ok_or("tree")?;
    // Master, Instruments, Bass, Returns and so on, with the voices folded.
    let press = |fixture: &mut Fixture, row: usize| -> Result<Choice, Error> {
        // The worker has no playback, so it takes the sources away after each choice.
        fixture.show(&sources, None)?;
        Driver::new(&mut fixture.ui).settle()?;
        let rows = fixture.ui.children(&tree)?;
        Driver::new(&mut fixture.ui).click(rows.get(row).ok_or("row")?)?;
        Ok(fixture.editor.arming.current())
    };
    assert!(matches!(press(&mut fixture, 1)?, Choice::Automatic));
    let chosen = press(&mut fixture, 2)?;
    assert!(matches!(chosen, Choice::Selected(t) if *t == fixture.channel));
    let chosen = press(&mut fixture, 0)?;
    assert!(matches!(chosen, Choice::Selected(t) if *t == fixture.master));
    Ok(())
}

#[test]
fn signals_are_under_the_mod_grid_that_they_are_in() -> Result<(), Error> {
    let (fixture, _) = fixture()?;
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    fixture.editor.changed(&snapshot)?;
    let signals: Arc<[Source]> = perty_render::owned_patch::jobs::mod_grid_signals(&snapshot)
        .map(|(target, name)| Source {
            target,
            label: name.clone(),
            name,
            owner: None,
        })
        .collect();
    fixture.show(&signals, None)?;
    let grids = &snapshot.document().data().mod_grids;
    let names: Vec<_> = grids.iter().map(|grid| grid.data().name.clone()).collect();
    assert_eq!(fixture.labels(Some("group-Mod Grid signals")), names);
    let mut found = 0;
    for grid in grids {
        let grid = grid.data();
        for label in fixture.labels(Some(&format!("grid-{}", grid.id.as_u64()))) {
            let full = format!("{} · {label}", grid.name);
            assert!(signals.iter().any(|signal| signal.name == full), "{full}");
            found += 1;
        }
    }
    assert_eq!(found, signals.len());
    Ok(())
}
