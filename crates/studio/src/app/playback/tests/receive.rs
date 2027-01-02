//! What each report from the worker changes in the UI state, without a worker.
mod arrangement;
mod note;
use super::*;
use crate::{document::Error, song::Song};
use live_edit::Phase;
use pert_ui::parameter::{EditSource, EditToken, ParameterId, ParameterSpec, ParameterState};
use perty_core::units::DeviceSampleRate;
use perty_project::{
    authoring::operations::{InstrumentEdit, InstrumentProperty, ProjectOperation},
    identity::NodeId,
};

type TestResult = Result<(), Error>;

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;

fn instrument() -> Result<InstrumentId, Error> {
    Ok(InstrumentId::try_from(23)?)
}

fn cutoff() -> Result<LiveParameterTarget, Error> {
    Ok(LiveParameterTarget::node_field(
        NodeId::try_from(43)?,
        "/cutoff",
    ))
}

fn field(path: &str) -> Result<LiveParameterTarget, Error> {
    Ok(LiveParameterTarget::NodeField {
        node: NodeId::try_from(43)?,
        path: path.into(),
    })
}

/// Writes one Filter field and returns the resulting project.
fn write(song: &mut Song, path: &str, json: &str) -> Result<ProjectSnapshot, Error> {
    let revision = song.core.snapshot().revision();
    song.write_field_json(revision.expected(), NodeId::try_from(43)?, path, json)?;
    Ok(song.core.snapshot())
}

/// A new revision that sounds the same.
fn rename(song: &mut Song) -> Result<ProjectSnapshot, Error> {
    song.apply(ProjectOperation::Instrument(InstrumentEdit::SetProperty {
        instrument: song.core.snapshot().document().data().instruments[0].id,
        property: InstrumentProperty::Name("Renamed".into()),
    }))?;
    Ok(song.core.snapshot())
}

fn token() -> Result<EditToken, Error> {
    let id = ParameterId::new(1, 1, "value")?;
    let mut state = ParameterState::new(id, ParameterSpec::new("Value", 0., 1., 0.)?);
    Ok(state.begin(pert_ui::parameter::Revision::INITIAL, EditSource::new(1))?)
}

/// The controller with one gesture the worker reports about.
struct Rig {
    _ui: Runtime,
    console: crate::console::Console,
    controller: Rc<Controller>,
    press: Arc<Press>,
}

impl Rig {
    fn new(snapshot: &ProjectSnapshot, source: Source, latch: bool) -> Result<Self, Error> {
        Self::on(None, snapshot, source, latch)
    }

    /// Plays through an audio output that has lost 48 frames.
    fn audible(snapshot: &ProjectSnapshot, source: Source) -> Result<Self, Error> {
        let gate = Arc::new(output::Gate::default());
        gate.start(output::Generation::FIRST);
        gate.fill(&mut [0.; 96], || None);
        Self::on(Some(gate), snapshot, source, false)
    }

    fn on(
        output: Option<Arc<output::Gate>>,
        snapshot: &ProjectSnapshot,
        source: Source,
        latch: bool,
    ) -> Result<Self, Error> {
        let ui = crate::test_runtime();
        let console = crate::console::Console::new(&ui);
        let controller = Controller::new(&ui, snapshot.clone(), &console)?;
        let press = Arc::new(Press {
            missing_at_press: FrameCount::ZERO,
            keys: Default::default(),
            output,
            source,
            revision: snapshot.revision(),
            controls: live_edit::Lane::default(),
            latch,
            release: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            load: Default::default(),
        });
        controller.state.current.replace(Some(press.clone()));
        Ok(Self {
            _ui: ui,
            console,
            controller,
            press,
        })
    }

    fn state(&self) -> &State {
        &self.controller.state
    }

    fn send(&self, event: Event) -> TestResult {
        Ok(self.state().receive(Report {
            press: self.press.clone(),
            event,
        })?)
    }

    fn publish(&self, phase: Phase, value: f32) -> Result<live_edit::Publication, Error> {
        Ok(self.press.controls.publish(live_edit::Edit {
            phase,
            revision: self.press.revision,
            target: cutoff()?,
            value: ParameterValue::new(value)?,
        })?)
    }

    fn draft(&self, target: LiveParameterTarget, restore: f32) -> TestResult {
        let value = ParameterValue::new(restore)?;
        let draft = Draft {
            token: token()?,
            edit: live_edit::Edit {
                phase: Phase::Preview,
                revision: self.press.revision,
                target: target.clone(),
                value,
            },
            restore_value: Some(value),
        };
        self.state().drafts.borrow_mut().insert(target, draft);
        Ok(())
    }

    fn reject(&self, target: LiveParameterTarget) -> TestResult {
        let rejection = (token()?, "Invalid value");
        self.state().rejected.borrow_mut().insert(target, rejection);
        Ok(self.state().show_rejections()?)
    }

    fn running(&self) -> Option<ProjectRevision> {
        self.controller.running_revision()
    }

    /// Whether the gesture ended, with its position and running project cleared.
    fn ended(&self) -> Result<bool, Error> {
        let ended = self.state().current.borrow().is_none();
        assert_eq!(ended, self.state().position.get()?.is_none());
        assert_eq!(ended, self.running().is_none());
        Ok(ended)
    }

    /// Something to clear when the gesture ends.
    fn play(&self, snapshot: &ProjectSnapshot) -> TestResult {
        self.state().position.set(Some(SongTick::new(1)))?;
        self.state()
            .running_snapshot
            .replace(Some(snapshot.clone()));
        self.state().status.set("Before".into())?;
        assert!(!self.ended()?);
        Ok(())
    }
}

#[test]
fn a_stopped_gesture_changes_nothing() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(
        &snapshot,
        Source::Key(instrument()?, MidiNote::A4, None),
        false,
    )?;
    rig.play(&snapshot)?;
    rig.press.stop.store(true, Ordering::Release);
    rig.send(Event::Position(SongTick::new(960)))?;
    rig.send(Event::Finished)?;
    assert!(!rig.ended()?);
    assert_eq!(rig.state().position.get()?, Some(SongTick::new(1)));
    assert_eq!(rig.state().status.get()?, "Before");
    Ok(())
}

/// Every report but the end is ignored, even a position.
fn reports_only_its_end(
    snapshot: &ProjectSnapshot,
    name: &str,
    source: impl Fn() -> Result<Source, Error>,
) -> TestResult {
    for (event, message) in [
        (Event::Finished, format!("Finished {name}")),
        (
            Event::Failed("no device".into()),
            format!("Cannot preview {name} · no device"),
        ),
    ] {
        let rig = Rig::new(snapshot, source()?, false)?;
        rig.play(snapshot)?;
        rig.send(Event::Position(SongTick::new(960)))?;
        rig.send(Event::Silent)?;
        rig.send(Event::TailLimit)?;
        assert_eq!(rig.state().position.get()?, Some(SongTick::new(1)));
        assert_eq!(rig.state().status.get()?, "Before");
        rig.send(event)?;
        assert!(rig.ended()?);
        assert_eq!(rig.state().status.get()?, message);
    }
    Ok(())
}

#[test]
fn samples_report_position_and_both_preview_sources_report_their_end() -> TestResult {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/echoing.ptz.zip");
    let snapshot = Song::open_native(&path)?.core.snapshot();
    let maps = snapshot.document().data().sampling.maps();
    let zone = maps.iter().flat_map(|m| m.zones()).next().ok_or("zone")?;
    let key = zone.settings().root_key();
    let preview = crate::app::samples::Preview::new(zone.sample(), zone.settings(), key);
    let rig = Rig::new(&snapshot, Source::Sample(preview), false)?;
    let at = zone.settings().region().start();
    rig.send(Event::SamplePosition(vec![(zone.sample(), at)]))?;
    assert_eq!(
        rig.controller.sample_head().get()?,
        vec![(zone.sample(), at)]
    );
    rig.send(Event::Finished)?;
    rig.send(Event::SamplePosition(vec![(zone.sample(), at)]))?;
    assert!(rig.controller.sample_head().get()?.is_empty());
    reports_only_its_end(&snapshot, "sample", || {
        let sample = crate::app::samples::Preview::new(zone.sample(), zone.settings(), key);
        Ok(Source::Sample(sample))
    })?;
    reports_only_its_end(&snapshot, "capture", || {
        let excerpt = crate::app::analyze::tests::excerpt().map_err(|e| e.to_string())?;
        Ok(Source::Capture(excerpt))
    })
}

#[test]
fn an_audio_output_shows_its_route_and_lost_frames() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let key = Source::Key(instrument()?, MidiNote::A4, None);
    let rig = Rig::audible(&snapshot, key)?;
    let state = rig.state();
    rig.send(Event::Rendering(VoiceCount::measured(1), None))?;
    let shown = state.status.get()?;
    assert!(shown.ends_with("1 voices · Audio output"), "{shown}");
    let released = "Released A4 · Instrument 23 · Audio output";
    rig.send(Event::Released(true))?;
    assert_eq!(state.status.get()?, released);
    // A loop's position reports lost frames as they happen.
    assert_eq!(state.underrun.get()?, "");
    rig.send(Event::PatternPosition(
        PatternId::try_from(7)?,
        LoopPassIndex::new(0),
        ClipTick::new(0),
    ))?;
    let underrun = state.underrun.get()?;
    assert!(underrun.contains("48 missing frames"), "{underrun}");
    rig.send(Event::Finished)?;
    assert_eq!(
        state.status.get()?,
        format!("{released} · Audio underrun: 48 missing frames")
    );
    Ok(())
}

#[test]
fn positions_reach_the_playhead_of_their_view() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(
        &snapshot,
        Source::Key(instrument()?, MidiNote::A4, None),
        false,
    )?;
    rig.send(Event::Position(SongTick::new(960)))?;
    assert_eq!(rig.state().position.get()?, Some(SongTick::new(960)));
    assert_eq!(rig.state().loop_at.get()?, None);
    let at = (
        PatternId::try_from(7)?,
        LoopPassIndex::new(3),
        ClipTick::new(480),
    );
    rig.send(Event::PatternPosition(at.0, at.1, at.2))?;
    assert_eq!(rig.state().loop_at.get()?, Some(at));
    assert_eq!(rig.state().position.get()?, Some(SongTick::new(960)));
    Ok(())
}

#[test]
fn confirmed_edits_advance_the_running_project() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let edits = [
        write(&mut song, "/cutoff", "700")?,
        write(&mut song, "/cutoff", "800")?,
        write(&mut song, "/cutoff", "900")?,
    ];
    let rig = Rig::new(
        &before,
        Source::Key(instrument()?, MidiNote::A4, None),
        false,
    )?;
    rig.play(&before)?;
    let state = rig.state();
    let mut published = Vec::new();
    for (edit, value) in edits.iter().zip([700., 800., 900.]) {
        let publication = rig.publish(Phase::Committed, value)?;
        let entry = (publication.id, edit.clone());
        state.pending_committed.borrow_mut().push_back(entry);
        published.push(publication);
    }
    let last = published.pop().ok_or("last")?;
    let second = published.pop().ok_or("second")?;
    state.waiting.set(Some((last.id, Phase::Committed)));
    rig.send(Event::Applied)?;
    assert_eq!(rig.running(), Some(before.revision()));
    // One receipt covers both earlier edits. The last one still waits.
    assert!(rig.press.controls.acknowledge(second)?);
    rig.send(Event::Applied)?;
    assert_eq!(rig.running(), Some(edits[1].revision()));
    assert_eq!(state.pending_committed.borrow().len(), 1);
    assert_eq!(state.waiting.get(), Some((last.id, Phase::Committed)));
    assert_eq!(state.live.get()?, "");
    assert!(rig.press.controls.acknowledge(last)?);
    rig.send(Event::Applied)?;
    assert_eq!(rig.running(), Some(edits[2].revision()));
    assert!(state.pending_committed.borrow().is_empty());
    assert_eq!(state.waiting.get(), None);
    assert_eq!(state.live.get()?, "cutoff 900 applied · Node 43");
    assert_eq!(state.status.get()?, "Before");
    Ok(())
}

#[test]
fn a_dismissed_preview_stops_waiting_but_a_commit_does_not() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(
        &snapshot,
        Source::Key(instrument()?, MidiNote::A4, None),
        false,
    )?;
    let state = rig.state();
    let first = rig.publish(Phase::Preview, 700.)?;
    let second = rig.publish(Phase::Preview, 800.)?;
    let third = rig.publish(Phase::Preview, 900.)?;
    rig.press.controls.record_dismissed(second.id);
    for (waiting, left) in [
        ((second.id, Phase::Preview), None),
        ((first.id, Phase::Preview), None),
        ((first.id, Phase::Restored), None),
        (
            (first.id, Phase::Committed),
            Some((first.id, Phase::Committed)),
        ),
        ((third.id, Phase::Preview), Some((third.id, Phase::Preview))),
    ] {
        state.waiting.set(Some(waiting));
        rig.send(Event::Applied)?;
        assert_eq!(state.waiting.get(), left);
    }
    Ok(())
}

impl Controller {
    /// Delivers what the worker of the running loop showed of a take.
    pub(in crate::app) fn deliver(&self, live: Live) -> Result<(), RuntimeError> {
        let press = self.state.current.borrow().clone();
        press.map_or(Ok(()), |press| {
            self.state.receive(Report {
                press,
                event: Event::Recording(live),
            })
        })
    }
}
