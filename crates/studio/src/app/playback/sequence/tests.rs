mod expression;
mod note_grid;
use super::super::press::Event;
use super::*;
use crate::{
    app::phrase::{self, Tone},
    document::Error,
    song::Song,
};
use perty_core::units::DeviceSampleRate;
use perty_project::{
    authoring::operations::{MusicalEdit, PatternTarget, ProjectOperation as Op},
    notes::{ClipTick, TickSpan},
};

#[test]
fn loop_monitor_resets_and_consumed_time_tracks_queue_depth() -> Result<(), Error> {
    let song = crate::app::tracker_lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let source = Sequence::new(
        Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let mut plan = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        id,
        data.instruments[0].id,
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let mut cursor = Cursor::new(&snapshot);
    let velocity = NoteVelocity::new(perty_project::sampling::UnitValue::MAX);
    for key in [60, 64, 67] {
        source.monitor(MidiNote::new(key)?, Some(velocity), None);
    }
    let mut pcm = [0.; 512];
    cursor.block(&source, &mut plan, &mut pcm)?;
    assert_eq!(plan.active_monitored_notes(), 3);
    assert_eq!(
        Cursor::consumed(&mut plan, FrameCount::new(256))?,
        Some(ClipTick::new(0))
    );
    source.monitor(MidiNote::C4, None, None);
    cursor.block(&source, &mut plan, &mut pcm)?;
    assert_eq!(plan.active_monitored_notes(), 2);
    Cursor::consumed(&mut plan, FrameCount::new(128))?;
    assert_eq!(plan.clock().consumed_frames(), FrameCount::new(384));
    source.release_keys(None);
    cursor.block(&source, &mut plan, &mut pcm)?;
    assert_eq!(plan.active_monitored_notes(), 0);
    assert!(plan.is_playing());
    for _ in 0..=MONITOR_CAPACITY {
        source.monitor(MidiNote::C4, Some(velocity), None);
    }
    cursor.block(&source, &mut plan, &mut pcm)?;
    assert_eq!(plan.active_monitored_notes(), 0);
    source.monitor(MidiNote::C4, None, None);
    cursor.block(&source, &mut plan, &mut pcm)?;
    let warning = cursor.warnings.summary().ok_or("lost warning")?;
    assert_eq!(warning, "Monitor input full · released all keys");
    Ok(())
}

#[test]
fn piano_roll_late_edit_changes_the_next_pass_without_rewriting_rendered_audio() -> Result<(), Error>
{
    let mut song = Song::phrase_lab()?;
    let mut draft = phrase::empty()?;
    let first = Tone {
        velocity: perty_project::notes::NoteVelocity::new(perty_project::sampling::UnitValue::MAX),
        pitch: MidiNote::new(69)?,
        start: ClipTick::new(960),
        length: TickSpan::new(480),
    };
    draft.notes.push(first.draft());
    song.apply(Op::CreatePattern(draft))?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let pattern = data.patterns.first().ok_or("pattern")?;
    let bar = Bar::read(&snapshot, pattern.id)?;
    let next = Tone {
        pitch: MidiNote::new(60)?,
        length: TickSpan::new(1920),
        ..first
    };
    song.apply(Op::Musical(MusicalEdit::ReplaceNote {
        pattern: PatternTarget::Existing(bar.id),
        note: bar.notes[0].0,
        draft: next.draft(),
    }))?;
    let edited = song.core.snapshot();
    for rate in [
        DeviceSampleRate::CD_QUALITY,
        DeviceSampleRate::DVD_QUALITY,
        DeviceSampleRate::STUDIO_QUALITY,
    ] {
        let lane = Sequence::new(bar.clone(), snapshot.revision(), None, Default::default());
        let mut cursor = Cursor::new(&snapshot);
        let mut voice = PatternLoopPlayback::prepare_pattern(
            &snapshot,
            data.patterns[0].id,
            data.instruments[0].id,
            rate,
        )?;
        let hz = usize::try_from(rate.as_u32())?;
        let mut pcm = vec![0.; 8 * hz];
        let mut starts = Vec::new();
        for (i, block) in pcm.chunks_mut(480).enumerate() {
            if i == hz / 200 {
                lane.update(&snapshot, &edited)?;
            }
            cursor.block(&lane, &mut voice, block)?;
            Cursor::consumed(&mut voice, FrameCount::ZERO)?;
            if starts.last() != Some(&voice.snapshot_revision()) {
                starts.push(voice.snapshot_revision());
            }
        }
        assert_eq!(starts, [snapshot.revision(), edited.revision()]);
        let (a, b) = pcm.split_at(4 * hz);
        let crossings = |bar: &[f32]| {
            bar[hz + hz / 10..hz + hz * 3 / 10]
                .windows(3)
                .step_by(2)
                .filter(|v| v[0] <= 0. && v[2] > 0.)
                .count()
        };
        assert!((42..=46).contains(&crossings(a)), "A4: {}", crossings(a));
        assert!((24..=28).contains(&crossings(b)), "C4: {}", crossings(b));
        assert!(a[hz * 5 / 2..hz * 3].iter().all(|v| v.abs() < 1e-6));
        assert!(b[hz * 5 / 2..hz * 3].iter().any(|v| v.abs() > 0.001));
    }
    Ok(())
}

#[test]
fn piano_roll_adjacent_steps_retrigger_across_wrap() -> Result<(), Error> {
    let mut song = Song::phrase_lab()?;
    let mut draft = phrase::empty()?;
    let key = MidiNote::new(69)?;
    for step in 0..16 {
        draft.notes.push(
            Tone {
                velocity: perty_project::notes::NoteVelocity::new(
                    perty_project::sampling::UnitValue::MAX,
                ),
                start: ClipTick::new(step * phrase::STEP.as_u64()),
                length: phrase::STEP,
                pitch: key,
            }
            .draft(),
        );
    }
    song.apply(Op::CreatePattern(draft))?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let bar = Bar::read(&snapshot, data.patterns[0].id)?;
    let source = Sequence::new(bar, snapshot.revision(), None, Default::default());
    let mut cursor = Cursor::new(&snapshot);
    let rate = DeviceSampleRate::CD_QUALITY;
    let mut voice = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        rate,
    )?;

    for _ in 0..740 {
        let mut pcm = [0.; 480];
        cursor.block(&source, &mut voice, &mut pcm)?;
        Cursor::consumed(&mut voice, FrameCount::ZERO)?;
    }
    assert_eq!(voice.clock().producer_position()?.pass().as_u64(), 2);
    Ok(())
}
#[test]
fn piano_roll_chord_releases_and_wraps_at_pattern_length() -> Result<(), Error> {
    let mut song = Song::phrase_lab()?;
    let mut draft = phrase::empty()?;
    draft.length = perty_project::patterns::ClipLength::try_from(1920)?;
    for pitch in [60, 67] {
        draft.notes.push(
            Tone {
                velocity: perty_project::notes::NoteVelocity::new(
                    perty_project::sampling::UnitValue::try_from(0.5)?,
                ),
                pitch: MidiNote::new(pitch)?,
                start: ClipTick::new(0),
                length: TickSpan::new(960),
            }
            .draft(),
        );
    }
    song.apply(Op::CreatePattern(draft))?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let source = Sequence::new(
        Bar::read(&snapshot, data.patterns[0].id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let mut cursor = Cursor::new(&snapshot);
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut voice = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        rate,
    )?;

    for i in 0..210 {
        let mut pcm = [0.; 480];
        cursor.block(&source, &mut voice, &mut pcm)?;
        Cursor::consumed(&mut voice, FrameCount::ZERO)?;
        if i == 10 {
            assert!(pcm.iter().any(|v| v.abs() > 0.001));
        }
        if i == 190 {
            assert!(voice.active_sequenced_notes() == 0);
        }
    }
    assert_eq!(voice.clock().producer_position()?.pass().as_u64(), 1);
    Ok(())
}

#[test]
fn piano_roll_seek_retires_same_pitch_before_retrigger() -> Result<(), Error> {
    let mut song = Song::phrase_lab()?;
    let mut draft = phrase::empty()?;
    for (start, level) in [(0, 1.0), (961, 0.25)] {
        draft.notes.push(
            Tone {
                start: ClipTick::new(start),
                length: TickSpan::new(960),
                pitch: MidiNote::C4,
                velocity: perty_project::notes::NoteVelocity::new(
                    perty_project::sampling::UnitValue::try_from(level)?,
                ),
            }
            .draft(),
        );
    }
    song.apply(Op::CreatePattern(draft))?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let source = Sequence::new(
        Bar::read(&snapshot, data.patterns[0].id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut voice = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        rate,
    )?;
    let mut cursor = Cursor::new(&snapshot);
    for tick in [100, 1200, 0, 961, 1921] {
        source.seek(ClipTick::new(tick))?;
        // The old gate releases for 250 ms. Check the new gate after 300 ms,
        // still before the release of the note chased at tick 1200.
        let mut pcm = vec![0.; 2 * 15_000];
        cursor.block(&source, &mut voice, &mut pcm)?;
        assert_eq!(voice.active_sequenced_notes() == 0, tick == 1921);
        if tick != 1921 {
            assert!(
                pcm[2 * 14_400..].iter().any(|v| v.abs() > 0.001),
                "silent after seek to {tick}"
            );
        }
        assert!(
            Cursor::consumed(&mut voice, FrameCount::ZERO)?
                .ok_or("playhead")?
                .as_u64()
                >= tick
        );
    }
    Ok(())
}

/// Plays blocks until the device has taken `until` frames, with one block queued.
fn play(
    source: &Sequence,
    cursor: &mut Cursor,
    plan: &mut PatternLoopPlayback,
    until: u64,
) -> Result<(), Error> {
    while plan.clock().consumed_frames().as_u64() < until {
        cursor.block(source, plan, &mut [0.; 512])?;
        let _tick = Cursor::consumed(plan, FrameCount::new(256))?;
        source.played.advance(plan.clock().consumed_frames());
    }
    Ok(())
}

#[test]
fn a_played_key_lands_where_the_loop_was_heard() -> Result<(), Error> {
    let song = crate::app::tracker_lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let source = Sequence::new(
        Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let mut plan = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        id,
        data.instruments[0].id,
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let mut cursor = Cursor::new(&snapshot);
    let on = Some(NoteVelocity::new(perty_project::sampling::UnitValue::MAX));
    let key = MidiNote::C4;
    // Nothing has sounded yet, so there is nothing to place the key on.
    source.monitor(key, on, None);
    play(&source, &mut cursor, &mut plan, 256)?;
    assert_eq!(cursor.heard(), None);
    source.monitor(key, None, None);

    source.played.start();
    let pass = plan.clock().loop_frames().as_u64();
    // Hold a key from the last beat into the next pass.
    for (press, release) in [(pass * 3 / 4, pass + pass / 8), (pass * 3 / 2, pass * 3)] {
        play(&source, &mut cursor, &mut plan, press)?;
        let pressed = plan.clock().audible_position()?.ok_or("position")?;
        source.monitor(key, on, None);
        // The worker reads the key later, which must not move it.
        play(&source, &mut cursor, &mut plan, press + 4096)?;
        let heard = cursor.heard().ok_or("press")?;
        assert_eq!((heard.pass, heard.held), (pressed.pass(), None));
        assert!(heard.start.as_u64().abs_diff(pressed.tick().as_u64()) <= 1);
        cursor.heard_delivered();
        assert_eq!(cursor.heard(), None);

        play(&source, &mut cursor, &mut plan, release)?;
        let released = plan.clock().consumed_frames().as_u64();
        let from = plan.clock().loop_frames().as_u64() * pressed.pass().as_u64()
            + pressed.frame_in_pass().as_u64();
        source.monitor(key, None, None);
        play(&source, &mut cursor, &mut plan, release + 256)?;
        let held = cursor.heard().and_then(|h| h.held).ok_or("release")?;
        let ticks = (released - from) * phrase::BAR.as_u64() / pass;
        assert!(held.as_u64().abs_diff(ticks) <= 2, "{held:?} {ticks}");
        cursor.heard_delivered();
    }

    // Every key of a chord is reported, in the order played.
    for key in [60, 64, 67] {
        source.monitor(MidiNote::new(key)?, on, None);
    }
    source.release_keys(None);
    for key in [60, 64, 67] {
        source.monitor(MidiNote::new(key)?, on, None);
    }
    let at = plan.clock().consumed_frames().as_u64();
    play(&source, &mut cursor, &mut plan, at + 256)?;
    for key in [60, 64, 67] {
        assert_eq!(cursor.heard().map(|h| h.key), Some(MidiNote::new(key)?));
        cursor.heard_delivered();
    }
    assert_eq!(cursor.heard(), None);
    // Releasing every key at once ends each of them.
    source.release_keys(None);
    play(&source, &mut cursor, &mut plan, at + 1024)?;
    for key in [60, 64, 67] {
        let heard = cursor.heard().ok_or("end")?;
        assert_eq!(heard.key, MidiNote::new(key)?);
        assert!(heard.held.is_some_and(|held| held.as_u64() > 0));
        cursor.heard_delivered();
    }

    // Seeking ends a held key where the loop was, and its release adds nothing.
    source.monitor(key, on, None);
    let at = plan.clock().consumed_frames().as_u64();
    play(&source, &mut cursor, &mut plan, at + 256)?;
    cursor.heard_delivered();
    source.seek(ClipTick::new(0))?;
    play(&source, &mut cursor, &mut plan, at + 1024)?;
    let held = cursor.heard().and_then(|h| h.held).ok_or("sought")?;
    assert!(held.as_u64() <= 100, "{held:?}");
    cursor.heard_delivered();
    source.monitor(key, None, None);
    play(&source, &mut cursor, &mut plan, at + 2048)?;
    assert_eq!(cursor.heard(), None);
    Ok(())
}

#[test]
fn a_stop_without_a_take_leaves_nothing_behind() -> Result<(), Error> {
    let keys = Keys::default();
    let press = || -> Result<Input, Error> {
        Ok(Input {
            lane: None,
            key: MidiNote::new(60)?,
            velocity: None,
            at: None,
        })
    };
    keys.stop_recording();
    assert!(keys.take()?.is_empty());
    let event = press()?;
    keys.push(|| event);
    keys.release(|| None);
    assert!(matches!(keys.take()?[..], [Step::ReleaseAll(_)]));
    // A take that has begun keeps its keys, and is stopped once.
    keys.queue().recording = true;
    let event = press()?;
    keys.push(|| event);
    keys.release(|| None);
    keys.stop_recording();
    keys.stop_recording();
    let steps = keys.take()?;
    assert!(matches!(
        steps[..],
        [Step::Key(_), Step::ReleaseAll(_), Step::Stop]
    ));
    keys.stop_recording();
    assert!(keys.take()?.is_empty());
    Ok(())
}

#[test]
fn the_time_of_a_key_is_read_while_the_worker_cannot_take_the_queue() -> Result<(), Error> {
    let keys = Keys::default();
    let key = MidiNote::new(60)?;
    let mut held = 0;
    keys.push(|| {
        held += u8::from(keys.0.try_lock().is_err());
        Input {
            lane: None,
            key,
            velocity: None,
            at: None,
        }
    });
    keys.release(|| {
        held += u8::from(keys.0.try_lock().is_err());
        None
    });
    assert_eq!(held, 2);
    Ok(())
}

#[test]
fn a_loss_of_warnings_or_shown_keys_is_told() -> Result<(), Error> {
    let mut warnings = Warnings::default();
    for number in (0..WARNING_CAPACITY).chain([0]) {
        warnings.insert(format!("Reason {number}"));
    }
    assert_eq!(warnings.0.len(), WARNING_CAPACITY);
    warnings.insert("Another");
    warnings.insert("And another");
    assert_eq!(warnings.0.len(), WARNING_CAPACITY + 1);
    assert!(warnings.summary().ok_or("summary")?.contains(MORE));

    let song = crate::app::tracker_lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let mut plan = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
    )?;
    let _ = plan.render(&mut [0.; 512])?;
    let mut cursor = Cursor::new(&snapshot);
    for count in 1..=MONITOR_CAPACITY + 1 {
        let input = Input {
            lane: None,
            key: MidiNote::C4,
            velocity: Some(NoteVelocity::new(perty_project::sampling::UnitValue::MAX)),
            at: Some(FrameCount::ZERO),
        };
        cursor.keys.place(plan.clock(), &input);
        assert_eq!(cursor.has_news(), count > MONITOR_CAPACITY);
    }
    let super::super::press::Event::Bar(_, Some(text)) = cursor.event(&cursor.standing(&plan))
    else {
        return Err("applied".into());
    };
    assert!(text.contains("Some played keys are not shown"), "{text}");
    cursor.told();
    assert!(!cursor.has_news());
    Ok(())
}

impl Cursor {
    /// One turn of the worker.
    fn block(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        samples: &mut [f32],
    ) -> Result<(), JobError> {
        self.follow(source, plan)?;
        self.render(source, plan, samples)
    }
}

#[test]
fn midi_chord_velocity_and_release_reach_preview_and_loop() -> Result<(), Error> {
    use perty_engine::midi_input::{Midi1Event, Midi1Input};
    use perty_project::sampling::UnitValue;
    use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};
    let song = crate::app::tracker_lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let instrument = data.instruments[0].id;
    let id = data.patterns[0].id;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let source = Sequence::new(
        Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let mut plan = PatternLoopPlayback::prepare_pattern(&snapshot, id, instrument, rate)?;
    let mut cursor = Cursor::new(&snapshot);
    let mut preview = Audition::prepare(
        &snapshot,
        instrument,
        MidiNote::C4,
        rate,
        CutoffControls::Available,
    )?;
    let mut loud = Audition::prepare(
        &snapshot,
        instrument,
        MidiNote::C4,
        rate,
        CutoffControls::Available,
    )?;
    loud.press()?;
    loud.add_key(
        MidiNote::new(67)?,
        perty_render::owned_patch::jobs::MidiVelocityByte::MAX,
    )?;
    preview.press()?;
    let mut pcm = [0.; 512];
    cursor.block(&source, &mut plan, &mut pcm)?;
    source.played.start();
    for (frame, bytes) in [(128, [0x9f, 67, 34]), (256, [0x9f, 67, 0])] {
        let input = Midi1Input::from_bytes(bytes)?;
        let (key, velocity) = match input.event() {
            Midi1Event::NoteOn { key, velocity } => (
                key,
                Some(NoteVelocity::new(UnitValue::try_from(velocity.as_f32())?)),
            ),
            Midi1Event::KeyRelease { key, .. } => (key, None),
            _ => return Err("unexpected controller".into()),
        };
        assert_eq!(input.channel().as_u8(), 16);
        assert!(
            super::super::worker::chord_edge(
                &mut preview,
                perty_core::midi::MidiChannel::CH1,
                key,
                velocity
            )?
            .is_none()
        );
        preview.render(&mut pcm)?;
        if velocity.is_some() {
            let mut reference = [0.; 512];
            loud.render(&mut reference)?;
            assert_ne!(
                pcm.as_slice(),
                reference.as_slice(),
                "soft chord played at maximum velocity"
            );
        }
        Cursor::consumed(&mut plan, FrameCount::new(128))?;
        source.played.advance(FrameCount::new(frame));
        source.monitor(key, velocity, None);
        cursor.block(&source, &mut plan, &mut pcm)?;
        assert_eq!(
            plan.active_monitored_notes(),
            usize::from(velocity.is_some())
        );
        if let Some(v) = velocity {
            assert_eq!(cursor.heard().ok_or("missing input")?.velocity, v);
        }
    }
    preview.release()?;
    preview.render(&mut pcm)?;
    assert!(preview.released());
    Ok(())
}

#[test]
fn two_monitored_presses_of_the_same_key_need_two_releases() -> Result<(), Error> {
    let song = crate::app::tracker_lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let source = Sequence::new(
        Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let mut plan = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        id,
        data.instruments[0].id,
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let mut cursor = Cursor::new(&snapshot);
    let press = Some(NoteVelocity::new(perty_project::sampling::UnitValue::MAX));
    for (velocity, held) in [(press, 1), (press, 2), (None, 1), (None, 0)] {
        source.monitor(MidiNote::C4, velocity, None);
        cursor.block(&source, &mut plan, &mut [0.; 512])?;
        assert_eq!(plan.active_monitored_notes(), held);
    }
    Ok(())
}

#[test]
fn midi_sweeps_coalesce_between_keys_and_pedal_edges() {
    use perty_render::owned_patch::jobs::MidiExpression;
    let keys = Keys::default();
    let sweep = |status| {
        for high in 0..=127 {
            for low in 0..=127 {
                assert!(keys.expression(MidiExpression::from_bytes([status, low, high]).unwrap()));
            }
        }
    };
    sweep(0xe0);
    keys.barrier();
    sweep(0xe0);
    keys.push(|| Input {
        lane: None,
        key: MidiNote::C4,
        velocity: None,
        at: None,
    });
    sweep(0xe0);
    sweep(0xe1);
    keys.reset_expression();
    let steps = keys.take().unwrap();
    assert_eq!(steps.len(), 5);
    assert!(matches!(steps[2], Step::Key(_)));
    assert!(
        matches!(&steps[4],Step::Expression(batch) if batch[1]==MidiExpression::reset(perty_core::midi::MidiChannel::new(2).unwrap()))
    );
}

#[test]
fn alternating_controls_keep_their_last_values_and_leave_room_for_release() {
    use perty_render::owned_patch::jobs::MidiExpression;
    let keys = Keys::default();
    for value in 0..=127 {
        for bytes in [[0xe0, 0, value], [0xb0, 1, value], [0xd0, value, 0]] {
            assert!(keys.expression(MidiExpression::from_bytes(bytes).unwrap()));
        }
    }
    let steps = keys.take().unwrap();
    assert!(
        matches!(&steps[..],[Step::Expression(batch)] if batch.len()==3 && batch[1]==MidiExpression::from_bytes([0xb0,1,127]).unwrap())
    );
}

#[test]
fn reset_and_overflow_both_survive_regardless_of_order() {
    use perty_render::owned_patch::jobs::MidiExpression;
    for reset_first in [true, false] {
        let keys = Keys::default();
        assert!(keys.expression(MidiExpression::from_bytes([0xe0, 127, 127]).unwrap()));
        if reset_first {
            keys.reset_expression();
        }
        for _ in 0..=MONITOR_CAPACITY {
            keys.push(|| Input {
                lane: None,
                key: MidiNote::C4,
                velocity: None,
                at: None,
            });
        }
        if !reset_first {
            keys.reset_expression();
        }
        let steps = keys.take().unwrap();
        assert!(
            matches!(&steps[..],[Step::Expression(batch),Step::Overflow(_)] if batch==&[MidiExpression::reset(perty_core::midi::MidiChannel::CH1)])
        );
    }
}
