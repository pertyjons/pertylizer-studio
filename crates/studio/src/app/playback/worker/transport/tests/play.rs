//! Runs the whole streaming loop without an audio device. A stand-in for the UI
//! drains reports with bounded waits. Reports are lossy or asynchronous, so the
//! tests fix causal order and outcomes and never count position reports.
use super::*;
use crate::{
    app::playback::{DEVICE_TEST, live_edit::Phase, output::Gate},
    document::Error,
    song::Song,
};
use pert_ui::{Capacity, Mailbox, Runtime, testing::Driver};
use perty_project::{
    authoring::operations::{ClipSource, PlaceClip, ProjectOperation, TrackTarget},
    graph::NodeDefinition,
    identity::NodeId,
};
use std::{cell::RefCell, rc::Rc, thread::JoinHandle};

type TestResult = Result<(), Error>;

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;
const BAR: u64 = SongTick::TICKS_PER_QUARTER * 4;

/// Places one bar of notes on the first track.
fn place(song: &mut Song, start: u64) -> TestResult {
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    song.apply(ProjectOperation::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern: data.patterns[0].id,
            transpose: perty_core::units::Semitones::ZERO.try_into()?,
            gain: perty_core::units::Gain::UNITY.try_into()?,
        },
        track: TrackTarget::Existing(data.tracks[0].id()),
        start: SongTick::new(start),
        length_override: None,
        loop_mode: perty_project::timeline::LoopMode::Clip,
        node_bindings: Vec::new(),
    }))
}

/// An arrangement of one bar.
pub(super) fn arranged() -> Result<Song, Error> {
    let mut song = crate::app::arrangement::lab()?;
    place(&mut song, 0)?;
    Ok(song)
}

pub(super) fn node(song: &Song, wanted: fn(&NodeDefinition) -> bool) -> Result<NodeId, Error> {
    let snapshot = song.core.snapshot();
    let nodes = &snapshot.document().data().instruments[0].patch.graph.nodes;
    let node = nodes.iter().find(|n| wanted(&n.definition)).ok_or("node")?;
    Ok(node.id)
}

/// Writes one field and returns the resulting project.
pub(super) fn write(
    song: &mut Song,
    node: NodeId,
    path: &str,
    json: &str,
) -> Result<ProjectSnapshot, Error> {
    let revision = song.core.snapshot().revision();
    song.write_field_json(revision.expected(), node, path, json)?;
    Ok(song.core.snapshot())
}

/// A change that needs a new plan.
pub(super) fn waveform(song: &mut Song, name: &str) -> Result<ProjectSnapshot, Error> {
    let oscillator = node(song, |d| matches!(d, NodeDefinition::Oscillator(_)))?;
    write(song, oscillator, "/waveform", &format!("\"{name}\""))
}

fn press(snapshot: &ProjectSnapshot, repeat: bool, output: Option<Arc<Gate>>) -> Arc<Press> {
    Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        keys: Default::default(),
        output,
        source: Source::Arrangement {
            repeat: AtomicBool::new(repeat),
            seek: Mutex::new(None),
            region: Default::default(),
            updates: Arc::new(ArrangementUpdates::new(snapshot.revision())),
        },
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    })
}

struct Stage {
    analysis: crate::app::analyze::Editor,
    ui: Runtime,
    reports: Option<Mailbox<Report>>,
    seen: Rc<RefCell<Vec<Event>>>,
    press: Arc<Press>,
    worker: Option<JoinHandle<Result<(), JobError>>>,
}

impl Stage {
    fn start(
        snapshot: &ProjectSnapshot,
        press: Arc<Press>,
        capacity: usize,
        device: Option<Device>,
    ) -> Result<Self, Error> {
        let ui = crate::test_runtime();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let received = seen.clone();
        let reports = ui.mailbox(Capacity::new(capacity)?, move |_, report: Report| {
            received.borrow_mut().push(report.event);
            Ok(())
        })?;
        let (sender, snapshot, owner) = (reports.sender(), snapshot.clone(), press.clone());
        let (analysis, input) = crate::app::analyze::Editor::monitoring(&ui)?;
        let worker =
            std::thread::spawn(move || play(&owner, &snapshot, device, RATE, &sender, &input));
        Ok(Self {
            analysis,
            ui,
            reports: Some(reports),
            seen,
            press,
            worker: Some(worker),
        })
    }

    /// Delivers the waiting reports.
    fn drain(&mut self) -> TestResult {
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }

    fn arrangement(&self) -> (&AtomicBool, &Mutex<Option<SongTick>>, &ArrangementUpdates) {
        let Source::Arrangement {
            repeat,
            seek,
            updates,
            ..
        } = &self.press.source
        else {
            unreachable!("every press in these tests is an arrangement");
        };
        (repeat, seek, updates)
    }

    /// Drains reports until `wanted` accepts one that arrived after `from`.
    fn wait(&mut self, from: usize, wanted: impl Fn(&Event) -> bool) -> Result<usize, Error> {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            self.drain()?;
            let found = self.seen.borrow().iter().skip(from).position(&wanted);
            if let Some(index) = found {
                return Ok(from + index);
            }
            if Instant::now() >= until {
                return Err("expected report did not arrive".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until the loop has applied an edit, without draining any report.
    fn receipt(&self, id: live_edit::PublicationId) -> Result<live_edit::Publication, Error> {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(receipt) = self.press.controls.take_receipt()?
                && receipt.id == id
            {
                return Ok(receipt);
            }
            if Instant::now() >= until {
                return Err("edit was not applied".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn publish(
        &self,
        phase: Phase,
        snapshot: &ProjectSnapshot,
        target: &LiveParameterTarget,
        value: f32,
    ) -> Result<live_edit::PublicationId, Error> {
        let edit = live_edit::Edit {
            phase,
            revision: snapshot.revision(),
            target: target.clone(),
            value: ParameterValue::new(value)?,
        };
        Ok(self.press.controls.publish(edit)?.id)
    }

    /// Joins the loop and drains what it reported last.
    fn join(&mut self) -> Result<Result<(), JobError>, Error> {
        let worker = self.worker.take().ok_or("already joined")?;
        let until = Instant::now() + Duration::from_secs(20);
        while !worker.is_finished() {
            if Instant::now() >= until {
                return Err("playback did not return".into());
            }
            if self.reports.is_some() {
                self.drain()?;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let result = worker.join().map_err(|_| "playback panicked")?;
        self.drain()?;
        Ok(result)
    }

    fn stop(&mut self) -> TestResult {
        self.press.stop.store(true, Ordering::Release);
        self.join()??;
        assert!(!self.seen.borrow().iter().any(finished));
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // A failed assertion must not leave the loop running.
        self.press.stop.store(true, Ordering::Release);
    }
}

fn finished(event: &Event) -> bool {
    matches!(event, Event::Finished)
}

fn position(event: &Event) -> Option<SongTick> {
    match event {
        Event::Position(at) => Some(*at),
        _ => None,
    }
}

fn updated_to(snapshot: &ProjectSnapshot) -> impl Fn(&Event) -> bool + use<> {
    let revision = snapshot.revision();
    move |event| matches!(event, Event::ArrangementUpdated(installed, ..) if installed.revision() == revision)
}

#[test]
fn natural_end_reports_prepared_first_and_finished_once_last() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 64, None)?;
    stage.join()??;
    let seen = stage.seen.borrow();
    assert!(matches!(
        seen.first(),
        Some(Event::ArrangementPrepared(rate, targets, warnings)) if warnings.is_empty() && *rate == RATE && !targets.is_empty()
    ));
    assert!(seen.last().is_some_and(finished));
    assert_eq!(seen.iter().filter(|event| finished(event)).count(), 1);
    // Positions only move forward and stay inside the arrangement.
    let positions: Vec<_> = seen.iter().filter_map(position).collect();
    assert!(positions.len() > 1);
    assert!(positions.is_sorted());
    assert!(positions.iter().all(|at| at.as_u64() <= BAR));
    Ok(())
}

#[test]
fn stopping_ends_playback_without_a_finished_report() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    stage.stop()?;

    // A press stopped before the loop starts reports nothing.
    let press = press(&snapshot, true, None);
    press.stop.store(true, Ordering::Release);
    let mut stage = Stage::start(&snapshot, press, 64, None)?;
    stage.join()??;
    assert!(stage.seen.borrow().is_empty());
    Ok(())
}

#[test]
fn seeks_move_the_playhead_and_ignore_targets_past_the_end() -> TestResult {
    let mut song = arranged()?;
    place(&mut song, BAR)?;
    let snapshot = song.core.snapshot();
    // Without repeat, only a seek can move the playhead backward.
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 64, None)?;
    let before = stage.wait(0, |event| position(event).is_some())?;
    let target = SongTick::new(BAR * 3 / 4);
    *stage.arrangement().1.lock().map_err(|_| "seek")? = Some(target);
    let moved = stage.wait(before, |event| {
        position(event).is_some_and(|at| at >= target)
    })?;
    // The jump skips the material between the two positions.
    let last_before = stage.seen.borrow()[..moved]
        .iter()
        .filter_map(position)
        .next_back()
        .ok_or("position")?;
    assert!(last_before.as_u64() < BAR / 2, "{last_before:?}");

    *stage.arrangement().1.lock().map_err(|_| "seek")? = Some(SongTick::new(0));
    let back = stage.wait(moved, |event| {
        position(event).is_some_and(|at| at.as_u64() < BAR / 4)
    })?;
    *stage.arrangement().1.lock().map_err(|_| "seek")? = Some(SongTick::new(BAR * 4));
    let until = Instant::now() + Duration::from_secs(5);
    while stage.arrangement().1.lock().map_err(|_| "seek")?.is_some() {
        assert!(Instant::now() < until, "seek request was not taken");
        std::thread::sleep(Duration::from_millis(1));
    }
    let from = stage.seen.borrow().len();
    let next = stage.wait(from, |event| position(event).is_some())?;
    // Playback goes on from where it was.
    let seen = stage.seen.borrow();
    let positions: Vec<_> = seen[back..=next].iter().filter_map(position).collect();
    assert!(positions.is_sorted());
    assert!(positions.iter().all(|at| at.as_u64() < BAR * 3 / 4));
    drop(seen);
    stage.stop()
}

#[test]
fn the_loop_of_the_project_can_change_while_it_plays() -> TestResult {
    let mut song = arranged()?;
    place(&mut song, BAR)?;
    let snapshot = song.core.snapshot();
    let press = press(&snapshot, false, None);
    let around = |start, end| {
        let Source::Arrangement { region, .. } = &press.source else {
            return Err::<(), Error>("arrangement".into());
        };
        *region.lock().map_err(|_| "region")? = Some(TransportLoop {
            start: SongTick::new(start),
            end: SongTick::new(end),
            enabled: true,
        });
        Ok(())
    };
    // It begins in the loop, and without repeat only the loop goes back.
    around(BAR / 2, BAR)?;
    let mut stage = Stage::start(&snapshot, press.clone(), 64, None)?;
    let late = stage.wait(0, |event| {
        position(event).is_some_and(|at| at.as_u64() > BAR * 7 / 8)
    })?;
    let back = stage.wait(late, |event| {
        position(event).is_some_and(|at| at.as_u64() < BAR * 5 / 8)
    })?;
    let positions: Vec<_> = (stage.seen.borrow().iter().filter_map(position)).collect();
    assert!(positions.iter().all(|at| at.as_u64() >= BAR / 2));
    around(0, BAR / 4)?;
    let first = stage.wait(back, |event| {
        position(event).is_some_and(|at| at.as_u64() < BAR / 4)
    })?;
    stage.wait(first + 10, |event| position(event).is_some())?;
    let seen = stage.seen.borrow();
    let mut positions = seen[first..].iter().filter_map(position);
    assert!(positions.all(|at| at.as_u64() <= BAR / 4));
    drop(seen);
    stage.stop()
}

#[test]
fn readings_follow_a_seek_with_its_generation() -> TestResult {
    let mut song = arranged()?;
    place(&mut song, BAR)?;
    let snapshot = song.core.snapshot();
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 64, None)?;
    let first = stage.arrangement().2.seek_generation();
    let origin = |event: &Event| match event {
        Event::Meters(_, levels) => levels.intervals.first().map(|i| i.origin),
        _ => None,
    };
    let from = stage.wait(0, |event| origin(event).is_some())?;
    let before = origin(&stage.seen.borrow()[from]);
    let target = SongTick::new(BAR);
    {
        let (_, seek, updates) = stage.arrangement();
        let mut slot = seek.lock().map_err(|_| "seek")?;
        *slot = Some(target);
        updates.advance_seek();
    }
    let second = stage.arrangement().2.seek_generation();
    let moved = stage.wait(
        from,
        |event| matches!(event, Event::Meters(generation, _) if *generation == second),
    )?;
    let seen = stage.seen.borrow();
    for (index, event) in seen.iter().enumerate() {
        if let Event::Meters(generation, levels) = event {
            assert!((*generation == first) == (index < moved));
            let old = levels.intervals.iter().any(|i| Some(i.origin) == before);
            assert_eq!(
                old,
                index < moved,
                "a window holds frames from one side only"
            );
        }
    }
    drop(seen);
    stage.stop()
}

#[test]
fn an_ignored_seek_drops_what_was_measured_before_it() -> TestResult {
    let mut song = arranged()?;
    place(&mut song, BAR)?;
    let snapshot = song.core.snapshot();
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    let mut apart = false;
    let mut from = 0;
    // A request right after a window has nothing to drop, so try several.
    for _ in 0..8 {
        let old = stage.arrangement().2.seek_generation();
        from = stage.wait(
            from,
            |event| matches!(event, Event::Meters(generation, _) if *generation == old),
        )?;
        std::thread::sleep(Duration::from_millis(20));
        {
            let (_, seek, updates) = stage.arrangement();
            let mut slot = seek.lock().map_err(|_| "seek")?;
            *slot = Some(SongTick::new(BAR * 9));
            updates.advance_seek();
        }
        let new = stage.arrangement().2.seek_generation();
        let next = stage.wait(
            from,
            |event| matches!(event, Event::Meters(generation, _) if *generation == new),
        )?;
        let seen = stage.seen.borrow();
        let windows = seen[..=next].iter().filter_map(|event| match event {
            Event::Meters(_, levels) => Some(levels),
            _ => None,
        });
        let windows: Vec<_> = windows.collect();
        let [last, first] = windows.last_chunk().ok_or("two")?;
        let end = last.intervals.last().ok_or("interval")?.range.end;
        let start = first.intervals.first().ok_or("interval")?.range.start;
        assert!(start >= end);
        apart |= start > end;
        from = next;
    }
    assert!(apart, "frames from before the request were kept");
    stage.stop()
}

#[test]
fn a_slow_reader_gets_every_frame_up_to_the_end() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    // The first report fills the only place until the song is over.
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 1, None)?;
    let player = ArrangementPlayback::prepare(&snapshot, RATE)?;
    let length = player.end_frame().as_u64();
    player.stop()?;
    std::thread::sleep(Duration::from_secs_f64(length as f64 / RATE.as_f64() + 0.5));
    stage.join()??;
    let seen = stage.seen.borrow();
    let mut next = 0;
    for event in seen.iter() {
        if let Event::Meters(_, levels) = event {
            assert_eq!(levels.unavailable, None);
            for interval in &levels.intervals {
                assert_eq!(interval.range.start.as_u64(), next);
                next = interval.range.end.as_u64();
            }
        }
    }
    // One quantum of silence comes before the first frame.
    assert_eq!(next, length + 64);
    assert!(seen.last().is_some_and(finished));
    Ok(())
}

#[test]
fn a_plan_installed_behind_a_full_mailbox_is_reported_before_the_end() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let next = waveform(&mut song, "Square")?;
    let player = ArrangementPlayback::prepare(&snapshot, RATE)?;
    let length = player.end_frame().as_u64() as f64 / RATE.as_f64();
    player.stop()?;
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 1, None)?;
    stage.arrangement().2.push(next.clone())?;
    // Nothing is read until the song is over.
    std::thread::sleep(Duration::from_secs_f64(length + 0.5));
    stage.join()??;
    let seen = stage.seen.borrow();
    let updated = seen.iter().position(updated_to(&next)).ok_or("update")?;
    let last = seen
        .iter()
        .rposition(|event| matches!(event, Event::Meters(..)))
        .ok_or("window")?;
    assert!(updated < last);
    assert!(seen.last().is_some_and(finished));
    Ok(())
}

#[test]
fn a_failure_behind_a_full_mailbox_is_reported_before_the_end() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let oscillator = node(&song, |d| matches!(d, NodeDefinition::Oscillator(_)))?;
    let refused = write(&mut song, oscillator, "/unison_voices", "8")?;
    let player = ArrangementPlayback::prepare(&snapshot, RATE)?;
    let length = player.end_frame().as_u64() as f64 / RATE.as_f64();
    player.stop()?;
    let mut stage = Stage::start(&snapshot, press(&snapshot, false, None), 1, None)?;
    stage.arrangement().2.push(refused.clone())?;
    // Nothing is read until the song is over.
    std::thread::sleep(Duration::from_secs_f64(length + 0.5));
    stage.join()??;
    let seen = stage.seen.borrow();
    assert!(seen.iter().any(|event| {
        matches!(event, Event::ArrangementWarning(revision, _) if *revision == refused.revision())
    }));
    assert!(seen.last().is_some_and(finished));
    Ok(())
}

#[test]
fn a_failure_after_the_last_block_is_reported() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let failed = waveform(&mut song, "Square")?;
    let press = press(&snapshot, false, None);
    let Source::Arrangement {
        repeat,
        seek,
        region,
        updates,
    } = &press.source
    else {
        return Err("arrangement".into());
    };
    let mut ui = crate::test_runtime();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let received = seen.clone();
    let reports = ui.mailbox(Capacity::new(8)?, move |_, report: Report| {
        received.borrow_mut().push(report.event);
        Ok(())
    })?;
    // The compiler gives up when everything has been rendered.
    let ready = Mutex::new(Some(CompiledCandidate {
        observation: None,
        snapshot: failed.clone(),
        outcome: Err("no route".into()),
    }));
    let mut playback = ArrangementPlayback::prepare(&snapshot, RATE)?;
    let playing = Mutex::new(playback.settings_base().clone());
    let (now, period) = (Instant::now(), Duration::from_millis(1));
    let mut clock = Clock::new(now, period);
    clock.end_with_next_block()?;
    Stream {
        observation: None,
        next_meter: now,
        generation: SeekGeneration::default(),
        seeking: None,
        press: &press,
        ui: &reports.sender(),
        repeat,
        seek,
        region,
        around: None,
        updates,
        ready: &ready,
        playing: &playing,
        playback: &mut playback,
        device: &mut None,
        notifications: PendingNotifications::default(),
        replacement: Replacement::new(&snapshot),
        edits: Edits::new(&snapshot),
        clock,
        underruns: UnderrunMonitor::new(now, period),
        period,
    }
    .run()?;
    playback.stop()?;
    Driver::new(&mut ui).settle()?;
    let seen = seen.borrow();
    assert!(seen.iter().any(|event| {
        matches!(event, Event::ArrangementWarning(revision, _) if *revision == failed.revision())
    }));
    assert!(seen.last().is_some_and(finished));
    Ok(())
}

#[test]
fn a_structural_edit_is_installed_and_a_superseded_one_is_not() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let superseded = waveform(&mut song, "Square")?;
    let newest = waveform(&mut song, "Triangle")?;
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    {
        let updates = stage.arrangement().2;
        // A newer revision is already known, so this one is compiled in vain.
        updates.advance_synced_ordinal(newest.revision());
        updates.push(superseded.clone())?;
        let until = Instant::now() + Duration::from_secs(20);
        while updates.pending.lock().map_err(|_| "updates")?.is_some() {
            assert!(Instant::now() < until, "compiler did not take the project");
            std::thread::sleep(Duration::from_millis(1));
        }
        updates.push(newest.clone())?;
    }
    let installed = stage.wait(0, updated_to(&newest))?;
    stage.wait(installed, |event| matches!(event, Event::Meters(_,levels) if levels.unavailable.is_none() && !levels.sources.is_empty()))?;
    // Playback goes on from the new plan.
    stage.wait(installed, |event| position(event).is_some())?;
    assert!(!stage.seen.borrow().iter().any(updated_to(&superseded)));
    let meter = stage.analysis.meter()?;
    let until = Instant::now() + Duration::from_secs(5);
    while meter.get()?.is_empty() {
        stage.drain()?;
        assert!(Instant::now() < until, "missing analysis after plan swap");
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop()
}

#[test]
fn a_failed_compile_warns_and_keeps_the_running_plan() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let oscillator = node(&song, |d| matches!(d, NodeDefinition::Oscillator(_)))?;
    // The document allows more voices than a plan does.
    let refused = write(&mut song, oscillator, "/unison_voices", "8")?;
    let repaired = write(&mut song, oscillator, "/unison_voices", "1")?;
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    stage.arrangement().2.push(refused.clone())?;
    let warned = stage.wait(0, |event| {
        matches!(event, Event::ArrangementWarning(revision, text) if *revision == refused.revision() && text.starts_with("Edit pending · "))
    })?;
    stage.wait(warned, |event| position(event).is_some())?;
    assert!(!stage.seen.borrow().iter().any(updated_to(&refused)));
    stage.arrangement().2.push(repaired.clone())?;
    stage.wait(warned, updated_to(&repaired))?;
    stage.stop()
}

#[test]
fn an_installation_notes_which_confirmation_came_before_it() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let filter = node(&song, |d| matches!(d, NodeDefinition::Filter(_)))?;
    let next = waveform(&mut song, "Square")?;
    let target = LiveParameterTarget::node_field(filter, "/cutoff");
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    let before = stage.publish(Phase::Preview, &snapshot, &target, 700.0)?;
    stage.wait(0, |event| matches!(event, Event::Applied))?;
    // Nobody has read the confirmation when the plan is installed.
    stage.arrangement().2.push(next.clone())?;
    stage.wait(0, updated_to(&next))?;
    assert_eq!(stage.press.controls.superseded(), before);
    let after = stage.publish(Phase::Preview, &next, &target, 800.0)?;
    let _receipt = stage.receipt(after)?;
    assert_eq!(stage.press.controls.superseded(), before);
    stage.stop()
}

#[test]
fn a_restore_after_a_plan_swap_takes_the_installed_value() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let filter = node(&song, |d| matches!(d, NodeDefinition::Filter(_)))?;
    let _changed = write(&mut song, filter, "/cutoff", "1000")?;
    let next = waveform(&mut song, "Square")?;
    let target = LiveParameterTarget::node_field(filter, "/cutoff");
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    // The preview is still held when the plan is replaced.
    let preview = stage.publish(Phase::Preview, &snapshot, &target, 700.0)?;
    let receipt = stage.receipt(preview)?;
    assert_eq!(receipt.edit.value.as_f32(), 700.0);
    stage.arrangement().2.push(next.clone())?;
    stage.wait(0, updated_to(&next))?;
    // The gesture ends with the value it began from, which the edit has changed.
    let restore = stage.publish(Phase::Restored, &snapshot, &target, 500.0)?;
    let receipt = stage.receipt(restore)?;
    assert_eq!(receipt.edit.value.as_f32(), 1000.0);
    assert_eq!(receipt.edit.revision, next.revision());

    // A rejected commit asks for a new plan and playback goes on.
    let _refused = stage.publish(Phase::Committed, &next, &target, -1.0)?;
    let rejected = stage.wait(0, |event| {
        matches!(event, Event::ArrangementLiveRejected(revision) if *revision == next.revision())
    })?;
    stage.wait(rejected, |event| position(event).is_some())?;
    stage.stop()
}

#[test]
fn edits_around_plan_swaps_are_all_confirmed() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let filter = node(&song, |d| matches!(d, NodeDefinition::Filter(_)))?;
    let target = LiveParameterTarget::NodeField {
        node: filter,
        path: "/resonance".into(),
    };
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    // One edit per swap, before the project is sent or a moment after. Nothing
    // else edits the parameter, so a later value cannot hide a lost one.
    for (round, delay) in [None, Some(0), Some(1), Some(2), Some(4), Some(8), Some(12)]
        .into_iter()
        .enumerate()
    {
        let name = ["Square", "Triangle"][round % 2];
        let value = [0.2, 0.4, 0.6][round % 3];
        let next = waveform(&mut song, name)?;
        let id = if let Some(delay) = delay {
            stage.arrangement().2.push(next.clone())?;
            std::thread::sleep(Duration::from_millis(delay));
            stage.publish(Phase::Preview, &next, &target, value)?
        } else {
            let id = stage.publish(Phase::Preview, &next, &target, value)?;
            stage.arrangement().2.push(next.clone())?;
            id
        };
        stage.wait(0, updated_to(&next))?;
        let receipt = stage.receipt(id)?;
        assert_eq!(receipt.edit.value.as_f32(), value);
    }
    stage.stop()
}

#[test]
fn a_full_mailbox_never_stalls_the_loop_or_loses_an_update() -> TestResult {
    let mut song = arranged()?;
    let snapshot = song.core.snapshot();
    let filter = node(&song, |d| matches!(d, NodeDefinition::Filter(_)))?;
    let next = waveform(&mut song, "Square")?;
    let target = LiveParameterTarget::NodeField {
        node: filter,
        path: "/resonance".into(),
    };
    // The first report fills the only place, and nothing drains it.
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 1, None)?;
    for value in [0.2, 0.3] {
        let id = stage.publish(Phase::Preview, &snapshot, &target, value)?;
        stage.receipt(id)?;
    }
    stage.arrangement().2.push(next.clone())?;
    // A restore from the older project is confirmed at the new revision only once
    // the new plan runs, so its update has met the full mailbox.
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let id = stage.publish(Phase::Restored, &snapshot, &target, 0.4)?;
        if stage.receipt(id)?.edit.revision == next.revision() {
            break;
        }
        assert!(Instant::now() < until, "the new plan was not installed");
    }
    let prepared = stage.wait(0, |event| matches!(event, Event::ArrangementPrepared(..)))?;
    assert_eq!(prepared, 0);
    stage.wait(0, updated_to(&next))?;
    stage.wait(0, |event| matches!(event, Event::Applied))?;
    stage.stop()
}

#[test]
fn a_closed_mailbox_ends_playback_without_an_error() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let mut stage = Stage::start(&snapshot, press(&snapshot, true, None), 64, None)?;
    stage.wait(0, |event| position(event).is_some())?;
    drop(stage.reports.take());
    stage.join()??;
    Ok(())
}

#[test]
fn a_device_failure_ends_playback_and_releases_the_device() -> TestResult {
    let _guard = DEVICE_TEST.lock().unwrap();
    let snapshot = arranged()?.core.snapshot();
    for _ in 0..2 {
        // The second round shows that the first one gave the device back.
        let gate = Arc::new(Gate::default());
        let device = Device::preloading(gate.clone())?;
        // Without a stream, starting the output fails after the preload.
        let press = press(&snapshot, true, Some(gate));
        let mut stage = Stage::start(&snapshot, press, 64, Some(device))?;
        let result = stage.join()?;
        assert!(matches!(result, Err(JobError::State)), "{result:?}");
        assert!(!stage.seen.borrow().iter().any(finished));
    }
    Ok(())
}
