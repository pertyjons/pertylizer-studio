use super::*;
use crate::{
    app::{
        phrase::Bar,
        playback::{
            metronome::Metronome,
            sequence::{Cursor, Sequence},
        },
    },
    document::Error,
    song::Song,
};
use perty_core::{midi::MidiChannel, units::DeviceSampleRate};
use perty_project::{
    authoring::{
        operations::HistoryDirection,
        recording::{CarryOutPolicy, LoopPassSelection, preview_loop_commit},
    },
    sampling::UnitValue,
    transport::TempoBpm,
};

/// A loop on this thread, with audio queued ahead as a device would have it.
struct Bench {
    song: Song,
    base: ProjectSnapshot,
    context: LoopNoteArmContext,
    source: TakeSource,
    open: Option<crate::document::OpenTake>,
    sequence: Sequence,
    cursor: Cursor,
    plan: PatternLoopPlayback,
    block: usize,
    queued: u64,
    _ui: pert_ui::Runtime,
    _done: pert_ui::Mailbox<String>,
}

impl Bench {
    fn new(
        rate: DeviceSampleRate,
        bpm: f64,
        block: usize,
        max_notes: RecordedNoteCount,
        count_in: bool,
    ) -> Result<Self, Error> {
        let mut project = crate::app::tracker_lab()?
            .core
            .snapshot()
            .document()
            .candidate();
        project.transport.default_tempo = TempoBpm::try_from(bpm)?;
        project.transport.tempo_changes.clear();
        let song = Song::of(project)?;
        let base = song.core.snapshot();
        let data = base.document().data();
        let pattern = data.patterns[0].id;
        let context = LoopNoteArmContext {
            base: base.clone(),
            pattern,
            source: SourceInterval::new(
                SongTick::new(0),
                SongTick::new(data.patterns[0].length.as_u64()),
            )?,
            destination: ClipTick::new(0),
            mode: NoteCommitMode::Overdub,
            quantization: RecordingQuantization::Off,
            max_passes: RecordedPassCount::try_new(PASSES)?,
        };
        let ui = crate::test_runtime();
        let done = ui.mailbox(pert_ui::Capacity::new(1)?, |_, _: String| Ok(()))?;
        let (source, handoff) = handoff(done.sender());
        let open = Some(song.core.open_take()?);
        let mut plan =
            PatternLoopPlayback::prepare_pattern(&base, pattern, data.instruments[0].id, rate)?;
        let sequence = Sequence::new(
            Bar::read(&base, pattern)?,
            base.revision(),
            None,
            Arc::default(),
        );
        sequence.played.start();
        let mut cursor = Cursor::new(&base);
        sequence.arm(Arm {
            count_in,
            max_notes,
            handoff,
        })?;
        cursor.begin(&sequence, &mut plan)?;
        assert!(cursor.recording.is_some());
        Ok(Self {
            song,
            base,
            context,
            source,
            open,
            sequence,
            cursor,
            plan,
            block,
            queued: 0,
            _ui: ui,
            _done: done,
        })
    }

    fn frame(&self, tick: u64) -> Result<u64, Error> {
        Ok(self
            .plan
            .clock()
            .tick_to_frame(ClipTick::new(tick))?
            .as_u64())
    }

    fn key(&self, key: u8, on: bool) -> Result<(), Error> {
        let velocity = on.then(|| NoteVelocity::new(UnitValue::MAX));
        self.sequence.monitor(MidiNote::new(key)?, velocity, None);
        Ok(())
    }

    /// Plays until the listener has heard `frame` frames.
    fn hear(&mut self, frame: u64) -> Result<(), Error> {
        let mut buffer = vec![0.; self.block * 2];
        loop {
            let rendered = self.plan.clock().rendered_frames().as_u64();
            let heard = frame.min(rendered.saturating_sub(self.queued));
            let _tick = Cursor::consumed(&mut self.plan, FrameCount::new(rendered - heard))?;
            self.sequence.played.advance(FrameCount::new(heard));
            if heard == frame {
                return Ok(());
            }
            self.cursor
                .render(&self.sequence, &mut self.plan, &mut buffer)?;
        }
    }

    /// Ends the take, and says whether keys were lost.
    fn end(&mut self) -> Result<bool, Error> {
        let mut buffer = vec![0.; self.block * 2];
        self.cursor
            .render(&self.sequence, &mut self.plan, &mut buffer)?;
        self.cursor.finish(&self.sequence, &mut self.plan, "")?;
        self.lost()
    }

    fn finished(&mut self) -> Result<&Finished, Error> {
        Ok(self.source.finished()?.ok_or("still recording")?)
    }

    fn lost(&mut self) -> Result<bool, Error> {
        Ok(self.finished()?.lost)
    }

    fn projection(&mut self) -> Result<OwnedLoopNoteProjection, Error> {
        Ok(self.finished()?.projection.clone())
    }
}

#[test]
fn ten_passes_keep_their_timing_at_every_rate_tempo_and_block() -> Result<(), Error> {
    for (rate, bpm, block, queued) in [
        (DeviceSampleRate::CD_QUALITY, 137., 37, 700),
        (DeviceSampleRate::DVD_QUALITY, 95., 256, 1024),
        (DeviceSampleRate::DVD_QUALITY, 240., 64, 0),
    ] {
        let mut bench = Bench::new(rate, bpm, block, TAKE_NOTES, false)?;
        bench.queued = queued;
        let length = bench.plan.clock().loop_frames().as_u64();
        for pass in 0..10 {
            let start = pass * length;
            // A chord, a repeated pitch, a release on the wrap and a key held over it.
            for (tick, key, on) in [
                (480, 72, true),
                (480, 76, true),
                (960, 72, false),
                (960, 76, false),
                (1000, 72, true),
                (1200, 72, false),
                (3000, 79, true),
                (3600, 84, true),
            ] {
                let at = start + bench.frame(tick)?;
                bench.hear(at)?;
                bench.key(key, on)?;
            }
            bench.hear(start + length)?;
            bench.key(79, false)?;
            let at = start + length + bench.frame(100)?;
            bench.hear(at)?;
            bench.key(84, false)?;
        }
        assert!(!bench.end()?);
        let projection = bench.projection()?;
        let of = |pass: u64| -> Vec<_> {
            let mut notes: Vec<_> = projection
                .segments
                .iter()
                .filter(|s| s.pass.as_u64() == pass)
                .map(|s| (s.start.as_u64(), s.end.as_u64(), s.pitch.as_u8(), s.attack))
                .collect();
            notes.sort_unstable();
            notes
        };
        let fresh = [
            (480, 960, 72, true),
            (480, 960, 76, true),
            (1000, 1200, 72, true),
            (3000, 3840, 79, true),
            (3600, 3840, 84, true),
        ];
        assert_eq!(of(1), fresh, "{bpm} bpm, {block} frames");
        for pass in 2..=10 {
            let mut expected = vec![(0, 100, 84, false)];
            expected.extend(fresh);
            assert_eq!(of(pass), expected, "pass {pass}, {bpm} bpm, {block} frames");
        }
        assert_eq!(of(11), [(0, 100, 84, false)]);
        // One undo step.
        let draft = bench.context.draft(
            LoopPassSelection::try_new(projection.passes[3..5].to_vec())?,
            CarryOutPolicy::TrimToSelection,
        );
        let preview = preview_loop_commit(&draft, &projection);
        // The first chosen pass begins with a note from the pass before it.
        assert!(preview.is_err());
        let draft = bench.context.draft(
            LoopPassSelection::try_new(projection.passes[..2].to_vec())?,
            CarryOutPolicy::TrimToSelection,
        );
        let preview = preview_loop_commit(&draft, &projection)?;
        let added = preview.inserted_notes.len();
        assert_eq!(added, 10);
        let core = &mut bench.song.core;
        assert_eq!(core.edit(preview.into_edit())?, None);
        let notes = |s: &ProjectSnapshot| s.document().data().patterns[0].notes.len();
        assert_eq!(notes(&core.snapshot()), notes(&bench.base) + added);
        core.change_history(
            core.snapshot().revision().expected(),
            HistoryDirection::Undo,
        )?;
        assert_eq!(
            core.snapshot().document().data().patterns,
            bench.base.document().data().patterns
        );
    }
    Ok(())
}

#[test]
fn count_in_waits_for_a_loop_start_and_records_nothing_before_it() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, true)?;
    let length = bench.plan.clock().loop_frames().as_u64();
    let early = bench.frame(960)?;
    bench.hear(early)?;
    bench.key(60, true)?;
    bench.hear(early + 4000)?;
    bench.key(60, false)?;
    bench.hear(early + 5000)?;
    let id = bench.context.pattern;
    let live = bench.cursor.recording.as_ref().ok_or("recording")?;
    let shown = live.live(&bench.plan, id)?.ok_or("preview")?;
    assert_eq!((shown.count_in, shown.notes), (Some(3), 0));
    bench.hear(length + early)?;
    bench.key(64, true)?;
    bench.hear(length + early + 4000)?;
    let live = bench.cursor.recording.as_ref().ok_or("recording")?;
    let shown = live.live(&bench.plan, id)?.ok_or("preview")?;
    assert_eq!((shown.count_in, shown.pass, shown.notes), (None, 1, 1));
    let parts = shown.parts(id, Some(ClipTick::new(1100)));
    assert!(parts[0].held && parts[0].recorded && !parts[0].continued);
    assert_eq!(parts[0].tone.length.as_u64(), 140);
    // The key is still down when recording ends, so the note ends there.
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].start.as_u64(), 960);
    Ok(())
}

#[test]
fn a_full_take_ends_with_every_note_it_accepted() -> Result<(), Error> {
    // Every held key reserves one note in each of the remaining passes.
    let max_notes = RecordedNoteCount::new(PASSES + 2);
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, max_notes, false)?;
    for key in 0..5 {
        let at = 2000 + 2000 * u64::from(key);
        bench.hear(at)?;
        if bench.cursor.recording.is_none() {
            break;
        }
        bench.key(60 + key, true)?;
        bench.hear(at + 1000)?;
        bench.key(60 + key, false)?;
    }
    bench.hear(14_000)?;
    assert!(bench.cursor.recording.is_none(), "the take ended by itself");
    assert!(!bench.lost()?);
    let projection = bench.projection()?;
    assert_eq!(projection.segments.len(), 3);
    assert!(projection.segments.iter().all(|s| s.attack));
    Ok(())
}

#[test]
fn releasing_all_keys_ends_the_recorded_notes() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.hear(4000)?;
    bench.key(60, true)?;
    bench.key(64, true)?;
    bench.hear(12_000)?;
    bench.sequence.release_keys(None);
    bench.hear(40_000)?;
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    let limit = u64::try_from(projection.segments.len())?;
    assert_eq!(limit, 2);
    for segment in &projection.segments {
        // Two ticks at this tempo are 50 frames. The keys end near frame 12000.
        assert!((470..=520).contains(&segment.end.as_u64()), "{segment:?}");
    }
    Ok(())
}

#[test]
fn lost_keys_end_the_take_as_partial() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.hear(4000)?;
    bench.key(60, true)?;
    bench.hear(8000)?;
    for _ in 0..=128 {
        bench.key(62, true)?;
    }
    bench.hear(12_000)?;
    assert!(bench.cursor.recording.is_none(), "the take ended by itself");
    assert!(bench.lost()?);
    Ok(())
}

#[test]
fn keys_that_wait_at_the_stop_belong_to_the_take() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    // Whether playback stops too, and how many keys follow the stop.
    for (stop_playback, later) in [(true, 0), (false, 1), (false, 129)] {
        let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
        bench.hear(4000)?;
        bench.key(60, true)?;
        bench.sequence.release_keys(None);
        if stop_playback {
            bench
                .cursor
                .close(&bench.sequence, &mut bench.plan, Ok(()))?;
        } else {
            bench.sequence.disarm();
            // After the stop, before the worker saw it: focus lost, then new keys and a
            // second click.
            bench.key(62, true)?;
            bench.sequence.release_keys(None);
            for _ in 0..later {
                bench.key(64, true)?;
            }
            bench.sequence.disarm();
            bench.cursor.input(&bench.sequence, &mut bench.plan)?;
            let heard = std::iter::from_fn(|| {
                let heard = bench.cursor.heard();
                bench.cursor.heard_delivered();
                heard.map(|heard| heard.key)
            });
            let silent = MidiNote::new(62)?;
            assert!(heard.take(8).all(|key| key != silent));
        }
        assert!(bench.cursor.recording.is_none());
        assert!(!bench.lost()?);
        let projection = bench.projection()?;
        assert_eq!(projection.segments.len(), 1);
    }
    Ok(())
}

#[test]
fn a_key_that_waits_when_the_passes_run_out_does_not_end_playback() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.hear(4000)?;
    // The plan seals the take by itself, and the cursor has not seen it yet.
    let _sealed = bench.plan.disarm_recording()?;
    bench.key(60, true)?;
    bench
        .cursor
        .close(&bench.sequence, &mut bench.plan, Ok(()))?;
    assert!(bench.cursor.recording.is_none());
    let heard = bench.cursor.heard().map(|heard| heard.key);
    assert_eq!(heard, Some(MidiNote::new(60)?));
    Ok(())
}

#[test]
fn a_key_that_waits_at_the_last_wrap_belongs_to_the_take() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    // So much waits in the device that the last wrap is heard before the next render.
    bench.queued = 4096;
    let passes = u64::try_from(PASSES)?;
    let end = bench.plan.clock().loop_frames().as_u64() * passes;
    bench.hear(end - 1000)?;
    bench.key(60, true)?;
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(rendered - end - 100))?;
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].pass.as_u64(), passes);
    Ok(())
}

#[test]
fn a_key_played_again_after_the_release_of_all_keys_keeps_its_length() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    bench.hear(4000)?;
    bench.key(60, true)?;
    bench.hear(8000)?;
    bench.sequence.release_keys(None);
    bench.key(60, true)?;
    // The clock moves on before the worker sees any of it.
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    bench.queued = rendered - 9000;
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(bench.queued))?;
    bench.sequence.played.advance(FrameCount::new(9000));
    bench.hear(20_000)?;
    bench.key(60, false)?;
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    let lengths: Vec<_> = projection
        .segments
        .iter()
        .map(|s| s.end.as_u64() - s.start.as_u64())
        .collect();
    assert_eq!(lengths.len(), 2);
    // 4000 and 12 000 frames.
    assert!(lengths[1] > 2 * lengths[0], "{lengths:?}");
    Ok(())
}

#[test]
fn a_stop_right_after_a_wrap_keeps_what_was_heard_of_the_new_pass() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    // So much waits in the device that no render follows the wrap that is heard.
    bench.queued = 4096;
    let length = bench.plan.clock().loop_frames().as_u64();
    bench.hear(length - 2000)?;
    bench.key(60, true)?;
    bench.hear(length - 1000)?;
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(rendered - length - 1000))?;
    bench.sequence.disarm();
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(!bench.lost()?);
    let projection = bench.projection()?;
    assert_eq!(projection.passes.len(), 2);
    assert_eq!(projection.segments.len(), 2);
    Ok(())
}

#[test]
fn a_released_key_after_the_last_pass_stays_silent_before_the_next_render() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    let end = bench.plan.clock().loop_frames().as_u64() * u64::try_from(PASSES)?;
    bench.hear(end - 1000)?;
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(rendered - end - 100))?;
    bench.sequence.played.advance(FrameCount::new(end + 100));
    bench.key(60, true)?;
    bench.sequence.release_keys(None);
    bench.key(62, true)?;
    assert!(bench.plan.is_recording_armed());
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    let heard = bench.cursor.heard().map(|heard| heard.key);
    assert_eq!(heard, Some(MidiNote::new(62)?));
    // The take has ended, so its end cannot release the key that is still held.
    assert!(!bench.plan.is_recording_armed());
    assert!(!bench.lost()?);
    Ok(())
}

#[test]
fn a_stop_exactly_at_a_wrap_adds_no_empty_pass() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    let length = bench.plan.clock().loop_frames().as_u64();
    bench.hear(length - 2000)?;
    bench.key(60, true)?;
    bench.hear(length - 1000)?;
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(rendered - length))?;
    bench.sequence.disarm();
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(!bench.lost()?);
    let projection = bench.projection()?;
    assert_eq!(projection.passes.len(), 1);
    assert_eq!(projection.segments.len(), 1);
    Ok(())
}

#[test]
fn a_render_after_a_wrap_that_is_just_heard_adds_no_empty_pass() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    let length = bench.plan.clock().loop_frames().as_u64();
    bench.hear(length - 2000)?;
    bench.key(60, true)?;
    bench.hear(length)?;
    // A device period can be longer than a block, so its count stands still here.
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    assert_eq!(projection.passes.len(), 1);
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].end.as_u64(), 3840);
    Ok(())
}

#[test]
fn keys_lost_after_the_last_pass_do_not_damage_the_take() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    let end = bench.plan.clock().loop_frames().as_u64() * u64::try_from(PASSES)?;
    bench.hear(end - 1000)?;
    let rendered = bench.plan.clock().rendered_frames().as_u64();
    let _tick = Cursor::consumed(&mut bench.plan, FrameCount::new(rendered - end - 100))?;
    bench.sequence.played.advance(FrameCount::new(end + 100));
    for _ in 0..=128 {
        bench.key(60, true)?;
    }
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(!bench.lost()?);
    Ok(())
}

#[test]
fn a_release_after_the_last_pass_leaves_the_key_whole() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    let end = bench.plan.clock().loop_frames().as_u64() * u64::try_from(PASSES)?;
    bench.hear(end - 2000)?;
    bench.key(60, true)?;
    bench.hear(end - 1000)?;
    // The device goes on before the worker reads its clock again.
    bench.sequence.played.advance(FrameCount::new(end + 100));
    bench.key(60, false)?;
    bench.sequence.disarm();
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(!bench.lost()?);
    let projection = bench.projection()?;
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].end.as_u64(), 3840);
    Ok(())
}

#[test]
fn a_key_in_the_last_half_tick_leaves_the_held_key_whole() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    let end = bench.plan.clock().loop_frames().as_u64() * u64::try_from(PASSES)?;
    bench.hear(end - 2000)?;
    bench.key(60, true)?;
    // A tick is 25 frames.
    bench.hear(end - 10)?;
    bench.key(62, true)?;
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(!bench.lost()?);
    let projection = bench.projection()?;
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].end.as_u64(), 3840);
    Ok(())
}

#[test]
fn a_take_waits_until_a_seek_is_heard() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    bench.hear(1000)?;
    bench.cursor.finish(&bench.sequence, &mut bench.plan, "")?;
    bench.sequence.seek(ClipTick::new(960))?;
    let done = bench
        ._ui
        .mailbox(pert_ui::Capacity::new(1)?, |_, _: String| Ok(()))?;
    let (_source, handoff) = handoff(done.sender());
    bench.sequence.arm(Arm {
        count_in: false,
        max_notes: TAKE_NOTES,
        handoff,
    })?;
    // The worker has not seen the seek, and a take would drop it.
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    assert!(bench.cursor.recording.is_none());
    let boundary = bench.plan.clock().rendered_frames().as_u64();
    let mut buffer = vec![0.; 512];
    bench.cursor.follow(&bench.sequence, &mut bench.plan)?;
    bench
        .cursor
        .render(&bench.sequence, &mut bench.plan, &mut buffer)?;
    assert!(bench.cursor.sought);
    bench.hear(boundary - 1)?;
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    assert!(bench.cursor.recording.is_none());
    bench.hear(boundary)?;
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    assert!(bench.cursor.recording.is_some());
    Ok(())
}

#[test]
fn without_a_count_in_a_take_begins_at_what_is_heard() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.queued = 4096;
    bench.hear(1000)?;
    bench.cursor.finish(&bench.sequence, &mut bench.plan, "")?;
    // Record again over the loop that already plays, with audio still in the device.
    let done = bench
        ._ui
        .mailbox(pert_ui::Capacity::new(1)?, |_, _: String| Ok(()))?;
    let (source, handoff) = handoff(done.sender());
    bench.source = source;
    bench.sequence.arm(Arm {
        count_in: false,
        max_notes: TAKE_NOTES,
        handoff,
    })?;
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    bench.hear(2000)?;
    bench.key(60, true)?;
    bench.hear(3000)?;
    bench.key(60, false)?;
    assert!(bench.plan.clock().rendered_frames().as_u64() > 3000);
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    bench.cursor.finish(&bench.sequence, &mut bench.plan, "")?;
    assert!(!bench.lost()?);
    assert_eq!(bench.projection()?.segments.len(), 1);
    Ok(())
}

#[test]
fn a_released_key_stays_silent_when_the_passes_ran_out() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.hear(4000)?;
    // The plan seals the take, and the queue does not know it yet.
    let _sealed = bench.plan.disarm_recording()?;
    bench.key(60, true)?;
    bench.sequence.release_keys(None);
    bench.key(62, true)?;
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    let heard = bench.cursor.heard().map(|heard| heard.key);
    assert_eq!(heard, Some(MidiNote::new(62)?));
    Ok(())
}

#[test]
fn a_new_take_begins_without_what_waited_before_it() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    // The first take ends by itself while a stop still waits.
    bench.key(60, true)?;
    bench.sequence.disarm();
    bench.cursor.finish(&bench.sequence, &mut bench.plan, "")?;
    let ui = crate::test_runtime();
    let done = ui.mailbox(pert_ui::Capacity::new(1)?, |_, _: String| Ok(()))?;
    let (_source, handoff) = handoff(done.sender());
    bench.sequence.arm(Arm {
        count_in: false,
        max_notes: TAKE_NOTES,
        handoff,
    })?;
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    assert!(bench.cursor.recording.is_some());
    assert_eq!(bench.sequence.drain()?, 0);
    bench.key(62, true)?;
    bench.sequence.disarm();
    bench.cursor.input(&bench.sequence, &mut bench.plan)?;
    assert!(
        bench.cursor.recording.is_none(),
        "the new take can be stopped"
    );
    Ok(())
}

#[test]
fn a_key_ahead_of_the_clock_ends_with_the_release_of_all_keys() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    for release in [true, false] {
        let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
        bench.hear(4000)?;
        // The device plays on before the worker reads its clock again.
        bench.sequence.played.advance(FrameCount::new(4200));
        bench.key(60, true)?;
        if release {
            bench.sequence.release_keys(None);
            bench.cursor.input(&bench.sequence, &mut bench.plan)?;
            bench.cursor.heard_delivered();
            let shown = bench.cursor.heard().ok_or("the end of the key")?;
            assert_eq!(shown.held, Some(perty_project::notes::TickSpan::new(0)));
            bench.hear(20_000)?;
        } else {
            bench.sequence.disarm();
            bench.cursor.input(&bench.sequence, &mut bench.plan)?;
        }
        assert!(!bench.end()?);
        let projection = bench.projection()?;
        assert_eq!(projection.segments.len(), 1);
        let segment = &projection.segments[0];
        let length = segment.end.as_u64() - segment.start.as_u64();
        assert!(length <= 2, "{segment:?}");
    }
    Ok(())
}

#[test]
fn a_failure_with_lost_keys_keeps_a_partial_take() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    bench.hear(4000)?;
    for _ in 0..=128 {
        bench.key(60, true)?;
    }
    let failed = Err(JobError::Limit("device"));
    let ended = bench.cursor.close(&bench.sequence, &mut bench.plan, failed);
    assert!(ended.is_err());
    assert!(bench.lost()?);
    Ok(())
}

/// Prints how much of each audio block the worker needs. No claim about other
/// hardware follows from it. Run it alone in a release build.
#[test]
#[ignore = "measures this machine"]
fn recording_load() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    let mut metronome = Metronome::new(bench.plan.clock())?;
    let mut buffer = [0.; 512];
    let mut spent = Vec::new();
    for block in 0..20_000_u32 {
        let key = 48 + u8::try_from((block / 16) % 24)?;
        if block % 16 < 2 {
            let chord = [0, 4, 7, 12, 16, 19, 24, 28];
            for step in chord {
                bench.key(key + step, block % 16 == 0)?;
            }
        }
        let begin = std::time::Instant::now();
        bench
            .cursor
            .render(&bench.sequence, &mut bench.plan, &mut buffer)?;
        metronome.mix(&mut buffer, FrameCount::ZERO, u64::MAX);
        let rendered = bench.plan.clock().rendered_frames();
        let _tick = Cursor::consumed(&mut bench.plan, FrameCount::ZERO)?;
        bench.sequence.played.advance(rendered);
        if block % 6 == 0
            && let Some(active) = &bench.cursor.recording
        {
            let _live = active.live(&bench.plan, bench.context.pattern)?;
        }
        spent.push(begin.elapsed());
        if bench.cursor.recording.is_none() {
            break;
        }
    }
    spent.sort_unstable();
    let period = 256. / rate.as_f64();
    let share = |at: usize| 100. * spent[at].as_secs_f64() / period;
    println!(
        "{} blocks of 256 frames at 48 kHz: median {:.2} %, 99 % {:.2} %, highest {:.2} %",
        spent.len(),
        share(spent.len() / 2),
        share(spent.len() * 99 / 100),
        share(spent.len() - 1)
    );
    Ok(())
}

#[test]
fn a_kept_take_keeps_the_document_open() -> Result<(), Error> {
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, TAKE_NOTES, false)?;
    assert!(bench.song.core.close_intent().is_err());
    assert!(bench.song.core.open_take().is_err());
    bench.open = None;
    assert!(bench.song.core.close_intent().is_ok());
    Ok(())
}

#[test]
fn applied_notes_may_overlap_at_one_pitch_without_hanging() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut bench = Bench::new(rate, 120., 256, TAKE_NOTES, false)?;
    let length = bench.plan.clock().loop_frames().as_u64();
    // The same key twice, at places that overlap once both passes are chosen.
    for (from, to) in [(100, 700), (length + 400, length + 1000)] {
        bench.hear(from)?;
        bench.key(72, true)?;
        bench.hear(to + 20_000)?;
        bench.key(72, false)?;
    }
    assert!(!bench.end()?);
    let projection = bench.projection()?;
    let mut context = bench.context.clone();
    context.mode = NoteCommitMode::Overdub;
    let draft = context.draft(
        LoopPassSelection::try_new(projection.passes.clone())?,
        CarryOutPolicy::Refuse,
    );
    let preview = preview_loop_commit(&draft, &projection)?;
    let layer =
        preview
            .inserted_notes
            .iter()
            .map(|n| perty_render::owned_patch::jobs::OverlayNote {
                start: n.draft.start,
                duration: n.draft.duration,
                pitch: n.draft.pitch,
                velocity: n.draft.velocity,
            });
    bench.sequence.layer(Some(Arc::new(layer.collect())))?;
    let mut buffer = [0.; 512];
    for _ in 0..40 {
        bench
            .cursor
            .render(&bench.sequence, &mut bench.plan, &mut buffer)?;
    }
    let core = &mut bench.song.core;
    assert_eq!(core.edit(preview.into_edit())?, None);
    let after = core.snapshot();
    bench.sequence.settle(true);
    bench.sequence.update(&bench.base, &after)?;
    // From the next loop start, the loop sounds exactly like a fresh one. Nothing
    // of the layer is left, and no key hangs.
    let mut fresh = PatternLoopPlayback::prepare_pattern(
        &after,
        bench.context.pattern,
        after.document().data().instruments[0].id,
        rate,
    )?;
    let count = |plan: &PatternLoopPlayback| plan.clock().rendered_frames().as_u64();
    let peak = |b: &[f32]| b.iter().fold(0_f32, |m, v| m.max(v.abs()));
    let end = (count(&bench.plan) / length + 2) * length;
    let (mut played, mut expected) = (Vec::new(), Vec::new());
    while count(&bench.plan) < end + length {
        let at = count(&bench.plan);
        bench
            .cursor
            .render(&bench.sequence, &mut bench.plan, &mut buffer)?;
        if at >= end {
            played.push(peak(&buffer));
        }
    }
    while count(&fresh) < 3 * length {
        let at = count(&fresh);
        let _progress = fresh.render(&mut buffer)?;
        if at >= 2 * length {
            expected.push(peak(&buffer));
        }
    }
    let loudest = |v: &[f32]| peak(v);
    assert!(loudest(&expected) > 0.);
    assert!((loudest(&played) - loudest(&expected)).abs() < 0.1 * loudest(&expected));
    Ok(())
}

#[test]
fn midi_and_ui_unisons_keep_independent_lengths() -> Result<(), Error> {
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, TAKE_NOTES, false)?;
    let a = MidiSlot::available(MidiChannel::CH1, |_| false).ok_or("first slot")?;
    let b =
        MidiSlot::available(MidiChannel::new(2)?, |lane| lane == a.lane).ok_or("second slot")?;
    let key = MidiNote::C4;
    let soft = NoteVelocity::new(UnitValue::try_from(0.25)?);
    for (tick, lane, velocity) in [
        (240, None, Some(soft)),
        (480, Some(a), Some(soft)),
        (720, Some(b), Some(soft)),
        (960, Some(b), None),
        (1200, None, None),
        (1440, Some(a), None),
    ] {
        bench.hear(bench.frame(tick)?)?;
        if let Some(slot) = lane {
            bench.sequence.midi(slot, key, velocity, None);
        } else {
            bench.sequence.monitor(key, velocity, None);
        }
    }
    assert!(!bench.end()?);
    let mut notes: Vec<_> = bench
        .projection()?
        .segments
        .iter()
        .map(|s| (s.start.as_u64(), s.end.as_u64()))
        .collect();
    notes.sort_unstable();
    assert_eq!(notes, [(240, 1200), (480, 1440), (720, 960)]);
    Ok(())
}

#[test]
fn midi_loss_seals_open_notes_and_preserves_a_controller_refusal() -> Result<(), Error> {
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, TAKE_NOTES, false)?;
    bench.hear(bench.frame(240)?)?;
    let slot = MidiSlot::available(MidiChannel::CH1, |_| false).ok_or("slot")?;
    bench.sequence.midi(
        slot,
        MidiNote::C4,
        Some(NoteVelocity::new(UnitValue::MAX)),
        None,
    );
    bench
        .sequence
        .controller(CaptureSourceEvent::SustainPedal { pressed: true }, None);
    bench.hear(bench.frame(720)?)?;
    bench.sequence.midi_lost();
    assert!(bench.end()?);
    let projection = bench.projection()?;
    assert!(projection.controllers);
    assert_eq!(projection.segments.len(), 1);
    assert_eq!(projection.segments[0].end.as_u64(), 720);
    assert!(bench.plan.is_playing());
    Ok(())
}

#[test]
fn midi_pedal_edges_do_not_merge_and_focus_loss_only_releases_ui_keys() -> Result<(), Error> {
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, TAKE_NOTES, false)?;
    let slot = MidiSlot::available(MidiChannel::CH1, |_| false).ok_or("slot")?;
    bench.hear(bench.frame(240)?)?;
    bench.sequence.midi(
        slot,
        MidiNote::C4,
        Some(NoteVelocity::new(UnitValue::MAX)),
        None,
    );
    bench.key(72, true)?;
    bench.hear(bench.frame(480)?)?;
    bench.sequence.release_keys(None);
    for pressed in [false, true, false] {
        bench
            .sequence
            .controller(CaptureSourceEvent::SustainPedal { pressed }, None);
    }
    bench.hear(bench.frame(960)?)?;
    bench.sequence.midi(slot, MidiNote::C4, None, None);
    assert!(!bench.end()?);
    let take = bench.projection()?;
    assert!(take.controllers);
    assert_eq!(
        take.segments
            .iter()
            .find(|s| s.pitch == MidiNote::C4)
            .ok_or("MIDI")?
            .end
            .as_u64(),
        960
    );
    assert_eq!(
        take.segments
            .iter()
            .find(|s| s.pitch.as_u8() == 72)
            .ok_or("UI")?
            .end
            .as_u64(),
        480
    );
    Ok(())
}

#[test]
fn midi_pedal_already_down_at_arm_blocks_apply() -> Result<(), Error> {
    let mut bench = Bench::new(DeviceSampleRate::DVD_QUALITY, 120., 256, TAKE_NOTES, false)?;
    bench.cursor.finish(&bench.sequence, &mut bench.plan, "")?;
    bench
        .sequence
        .controller(CaptureSourceEvent::SustainPedal { pressed: true }, None);
    let (source, handoff) = handoff(bench._done.sender());
    bench.source = source;
    bench.sequence.arm(Arm {
        count_in: false,
        max_notes: TAKE_NOTES,
        handoff,
    })?;
    bench.cursor.begin(&bench.sequence, &mut bench.plan)?;
    bench.hear(bench.frame(240)?)?;
    bench.key(72, true)?;
    bench
        .sequence
        .controller(CaptureSourceEvent::SustainPedal { pressed: false }, None);
    bench.hear(bench.frame(480)?)?;
    bench.key(72, false)?;
    assert!(!bench.end()?);
    assert!(bench.projection()?.controllers);
    Ok(())
}
