use super::*;
use std::collections::VecDeque;

#[test]
fn variable_periods_and_stale_or_invalid_frames() {
    let gate = Gate::default();
    let old = Generation::FIRST;
    let new = old.next().unwrap();
    let frame = Frame {
        generation: new,
        stereo: [0.5, -0.5],
    };
    let mut queue = VecDeque::from([
        Frame {
            generation: old,
            ..frame
        },
        Frame {
            stereo: [f32::NAN, 1.],
            ..frame
        },
        frame,
        frame,
    ]);
    gate.start(new);
    for size in [0, 1, 2, 1, 3, 64, 257, 1024] {
        let mut out = vec![1.; size * 2];
        let mut pops = 0;
        gate.fill(&mut out, || {
            pops += 1;
            queue.pop_front()
        });
        assert_eq!(pops, size);
        if size == 2 {
            assert_eq!(out, [0., 0., 0.0625, -0.0625]);
        } else if size == 1 && queue.is_empty() {
            assert_eq!(out, [0.0625, -0.0625]);
        } else {
            assert!(out.iter().all(|v| *v == 0.));
        }
    }
    assert_eq!(gate.missing(), FrameCount::new(3 + 64 + 257 + 1024));
    // The stale frame and the silence were no part of this stream.
    assert_eq!(gate.consumed(), FrameCount::new(3));
    gate.rewind();
    assert_eq!(gate.consumed(), FrameCount::ZERO);
    assert!(Generation(u64::MAX).next().is_none());
}

#[test]
fn mute_generation_change_or_fault_silences_the_entire_callback() {
    for action in [
        Gate::mute,
        |gate: &Gate| gate.start(Generation(2)),
        Gate::fault,
    ] {
        let gate = Gate::default();
        let mut out = [1.; 8];
        gate.fill(&mut out, || panic!("drained preload before start"));
        assert_eq!(out, [0.; 8]);
        gate.start(Generation::FIRST);
        let mut calls = 0;
        gate.fill(&mut out, || {
            calls += 1;
            if calls == 3 {
                action(&gate);
            }
            Some(Frame {
                generation: Generation::FIRST,
                stereo: [1., 1.],
            })
        });
        assert_eq!(out, [0.; 8]);
        gate.fault();
        gate.start(Generation(3));
        gate.fill(&mut out, || None);
        assert_eq!(out, [0.; 8]);
        assert_eq!(gate.missing(), FrameCount::ZERO);
    }
}

#[test]
fn native_stereo_reaches_variable_buffers_and_stops_with_a_full_queue()
-> Result<(), crate::document::Error> {
    use perty_core::{midi::MidiNote, units::DeviceSampleRate};
    use perty_project::identity::InstrumentId;
    use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};

    let mut song = crate::song::Song::connection_lab()?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable)?;
    let gate = Gate::default();
    let mut generation = Generation::FIRST;
    let mut queue = VecDeque::with_capacity(1024);
    for rate in [
        DeviceSampleRate::CD_QUALITY,
        DeviceSampleRate::DVD_QUALITY,
        DeviceSampleRate::STUDIO_QUALITY,
    ] {
        let mut plan = Audition::prepare(
            &song.core.snapshot(),
            InstrumentId::try_from(23)?,
            MidiNote::new(69)?,
            rate,
            CutoffControls::Available,
        )?;
        plan.press()?;
        let mut pcm = [0.; 512];
        for _ in 0..4 {
            plan.render(&mut pcm)?;
            for &stereo in pcm.as_chunks::<2>().0 {
                queue.push_back(Frame { generation, stereo });
            }
        }
        assert_eq!(queue.len(), 1024);
        gate.start(generation);
        let mut audible = false;
        for frames in [17, 127, 240, 128] {
            let mut out = vec![0.; frames * 2];
            gate.fill(&mut out, || queue.pop_front());
            assert!(
                out.iter()
                    .all(|sample| sample.is_finite() && sample.abs() <= 1.)
            );
            audible |= out.iter().any(|sample| sample.abs() > 0.0001);
        }
        assert!(audible, "no signal at {rate:?}");
        for _ in 0..2 {
            plan.render(&mut pcm)?;
            for &stereo in pcm.as_chunks::<2>().0 {
                queue.push_back(Frame { generation, stereo });
            }
        }
        assert_eq!(queue.len(), 1024);
        gate.mute();
        plan.interrupt()?;
        generation = generation.next().ok_or("generation exhausted")?;
        gate.start(generation);
        let mut output = [1.; 2048];
        gate.fill(&mut output, || queue.pop_front());
        assert!(output.iter().all(|sample| *sample == 0.));
        assert!(queue.is_empty());
        assert_eq!(gate.missing(), FrameCount::ZERO);
        gate.mute();
    }
    Ok(())
}

#[test]
fn an_invalid_callback_is_terminal_and_consumes_nothing() {
    let gate = Gate::default();
    gate.admit(FrameCount::new(2));
    gate.start(Generation::FIRST);
    let mut oversized = [1.; 6];
    gate.callback(&mut oversized, || panic!("must not consume PCM"));
    assert_eq!(oversized, [0.; 6]);
    assert!(gate.failed());
    assert!(gate.reason().unwrap().contains("size changed"));
    let mut later = [1.; 4];
    gate.callback(&mut later, || panic!("failed epoch"));
    assert_eq!(later, [0.; 4]);
    assert_eq!(gate.observed(), FrameCount::ZERO);
    assert_eq!(gate.consumed(), FrameCount::ZERO);
}
