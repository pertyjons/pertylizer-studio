//! Clock drift, seeks, stops and input timestamps.
use super::*;

#[test]
fn loop_clock_ten_passes_zero_drift_at_44100_and_48000_across_tempos_and_block_sizes() {
    for rate_hz in [44_100u32, 48_000u32] {
        let rate = DeviceSampleRate::new(rate_hz).unwrap();
        for bpm in [93.0_f64, 120.0_f64, 137.5_f64] {
            let (service, pattern_id, instrument_id) = open_subtractive_service(bpm, 3840);
            let snapshot = service.read().snapshot().clone();
            let mut player =
                PatternLoopPlayback::prepare_pattern(&snapshot, pattern_id, instrument_id, rate)
                    .unwrap();

            let ref_tempo = TempoMap::new(
                Bpm::new(bpm).unwrap(),
                &[],
                perty_engine::quantities::SampleRate::new(rate.as_f32()).unwrap(),
            )
            .unwrap();
            let expected_loop_frames = ref_tempo
                .position_of(MusicalTick::new(3840))
                .unwrap()
                .as_u64();
            assert_eq!(player.clock().loop_frames().as_u64(), expected_loop_frames);

            // Check input timestamp mapping across 10 full passes for known tick positions.
            for pass in 0..10u64 {
                for tick in [0u64, 480, 960, 1440, 2880, 3600] {
                    let ref_frame = ref_tempo
                        .position_of(MusicalTick::new(tick))
                        .unwrap()
                        .as_u64();
                    let engine_time = SampleTime::new(pass * expected_loop_frames + ref_frame);
                    let mapped = player.clock().map_input_timestamp(engine_time).unwrap();
                    assert_eq!(mapped.capture_pass(), LoopPassIndex::new(pass));
                    assert_eq!(mapped.projected_pass(), LoopPassIndex::new(pass));
                    assert_eq!(mapped.frame_in_pass(), FrameCount::new(ref_frame));
                    assert_eq!(mapped.tick(), ClipTick::new(tick));
                    assert_eq!(mapped.frame_error(), FrameDelta::ZERO);
                    assert_eq!(mapped.applied_offset(), FrameDelta::ZERO);
                }
            }

            // Drive actual rendering across odd block sizes for 2 full passes and verify exact wrap count.
            let total_target = expected_loop_frames * 2;
            let block_sizes = [37usize, 64, 128, 256, 513];
            let mut rendered = 0u64;
            let mut wraps = LoopWrapCount::ZERO;
            let mut idx = 0usize;
            while rendered < total_target {
                let want = block_sizes[idx % block_sizes.len()]
                    .min(usize::try_from(total_target - rendered).unwrap());
                idx += 1;
                let mut buf = vec![0.0f32; want * 2];
                let progress = player.render(&mut buf).unwrap();
                wraps = wraps.checked_add(progress.wraps_completed).unwrap();
                rendered += want as u64;
            }
            assert_eq!(wraps, LoopWrapCount::new(2));
            assert_eq!(
                player.clock().rendered_frames(),
                FrameCount::new(total_target)
            );
            let prod = player.clock().producer_position().unwrap();
            assert_eq!(prod.pass(), LoopPassIndex::new(2));
            assert_eq!(prod.frame_in_pass(), FrameCount::ZERO);
            player.interrupt().unwrap();
        }
    }
}

#[test]
fn audible_clock_tracks_consumed_frames_and_records_single_calibrated_offset() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snapshot = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snapshot, pattern_id, instrument_id, rate).unwrap();

    // Render 4096 frames ahead into the output buffer; device has consumed 0 frames.
    let mut buf = vec![0.0f32; 4096 * 2];
    let progress = player.render(&mut buf).unwrap();
    assert_eq!(progress.producer.frame_in_pass(), FrameCount::new(4096));
    assert_eq!(progress.audible.unwrap().frame_in_pass(), FrameCount::ZERO);
    assert_eq!(player.clock().queue_delay_frames(), FrameCount::new(4096));

    // Advance consumed frames to 1000; audible playhead moves to 1000 (not 4096).
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(1000))
        .unwrap();
    assert_eq!(
        player
            .clock()
            .audible_position()
            .unwrap()
            .unwrap()
            .frame_in_pass(),
        FrameCount::new(1000)
    );
    assert_eq!(player.clock().queue_delay_frames(), FrameCount::new(3096));

    // Retreating or exceeding rendered frames is refused.
    assert!(
        player
            .clock_mut()
            .record_consumed_frames(FrameCount::new(500))
            .is_err()
    );
    assert!(
        player
            .clock_mut()
            .record_consumed_frames(FrameCount::new(5000))
            .is_err()
    );

    // Single calibrated offset shifts audible time and is recorded on MappedInputPosition.
    let offset = FrameDelta::new(-250);
    player.clock_mut().set_calibrated_offset(offset).unwrap();
    assert_eq!(
        player.clock().audible_engine_time().unwrap(),
        Some(SampleTime::new(750))
    );
    let mapped = player
        .clock()
        .map_input_timestamp(SampleTime::new(1250))
        .unwrap();
    assert_eq!(mapped.frame_in_pass(), FrameCount::new(1000));
    assert_eq!(mapped.tick(), ClipTick::new(40));
    assert_eq!(mapped.applied_offset(), offset);

    // Pre-roll before stream frame 0 is explicit None, not silently clamped to 0.
    player
        .clock_mut()
        .set_calibrated_offset(FrameDelta::new(-1500))
        .unwrap();
    assert_eq!(player.clock().audible_engine_time().unwrap(), None);
    assert_eq!(player.clock().audible_position().unwrap(), None);
    player.interrupt().unwrap();
}

#[test]
fn stop_panic_and_resume_keep_stream_consumption_and_reject_stopped_input_mapping() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    // 120 BPM @ 48 kHz -> 25 frames per tick, 960 ticks = 24,000 frames.
    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snapshot = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snapshot, pattern_id, instrument_id, rate).unwrap();

    // Play 1000 frames -> loop is at frame 1000 (tick 40).
    let mut b1 = vec![0.0f32; 1000 * 2];
    assert!(player.render(&mut b1).unwrap().event_diagnostics.is_empty());
    assert_eq!(player.clock().rendered_frames(), FrameCount::new(1000));
    assert_eq!(
        player.clock().producer_position().unwrap().frame_in_pass(),
        FrameCount::new(1000)
    );

    // Stop and render 2000 silent/monitored frames: stream clock advances to 3000 while loop holds at 1000!
    player.stop_playback().unwrap();
    let mut b2 = vec![0.0f32; 2000 * 2];
    assert!(player.render(&mut b2).unwrap().event_diagnostics.is_empty());
    assert_eq!(player.clock().rendered_frames(), FrameCount::new(3000));
    assert_eq!(
        player.clock().producer_position().unwrap().frame_in_pass(),
        FrameCount::new(1000)
    );
    // Device consumption across the stopped period succeeds without diverging!
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(2500))
        .unwrap();
    // Input stamped during the stopped interval [1000, 3000) MUST refuse mapping.
    assert!(
        player
            .clock()
            .map_input_timestamp(SampleTime::new(2000))
            .is_err()
    );

    // Resume at stream frame 3000 and render 500 frames -> stream is at 3500, loop is at 1500 (tick 60)!
    player.resume_playback().unwrap();
    let mut b3 = vec![0.0f32; 500 * 2];
    assert!(player.render(&mut b3).unwrap().event_diagnostics.is_empty());
    assert_eq!(player.clock().rendered_frames(), FrameCount::new(3500));
    assert_eq!(
        player.clock().producer_position().unwrap().frame_in_pass(),
        FrameCount::new(1500)
    );
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(3500))
        .unwrap();
    // Input at stream frame 3250 maps to loop frame 1000 + 250 = 1250 (tick 50)!
    let mapped = player
        .clock()
        .map_input_timestamp(SampleTime::new(3250))
        .unwrap();
    assert_eq!(mapped.capture_pass(), LoopPassIndex::ZERO);
    assert_eq!(mapped.projected_pass(), LoopPassIndex::ZERO);
    assert_eq!(mapped.frame_in_pass(), FrameCount::new(1250));
    assert_eq!(mapped.tick(), ClipTick::new(50));
    player.interrupt().unwrap();
}

#[test]
fn seek_pruning_refuses_stale_input_timestamps_instead_of_mismapping() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snapshot = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snapshot, pattern_id, instrument_id, rate).unwrap();

    let mut b1 = vec![0.0f32; 1000 * 2];
    assert!(player.render(&mut b1).unwrap().event_diagnostics.is_empty());
    // Seek to tick 480 (frame 12,000) at rendered_origin = 1000.
    player.seek(ClipTick::new(480)).unwrap();
    let mut b2 = vec![0.0f32; 500 * 2];
    assert!(player.render(&mut b2).unwrap().event_diagnostics.is_empty());

    // Advance consumed frames past the seek boundary (1200 >= 1000), pruning the pre-seek segment.
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(1200))
        .unwrap();

    // A stale timestamp from before the pruned seek (e.g., frame 500 < 1000) MUST refuse!
    assert!(
        player
            .clock()
            .map_input_timestamp(SampleTime::new(500))
            .is_err()
    );
    // Changing calibrated_offset so audible time falls before pruned history (1200 - 300 = 900 < 1000) refuses!
    assert!(
        player
            .clock_mut()
            .set_calibrated_offset(FrameDelta::new(-300))
            .is_err()
    );
    // A valid post-seek timestamp (frame 1250) maps accurately to 12,000 + 250 = 12,250 (tick 490)!
    let mapped = player
        .clock()
        .map_input_timestamp(SampleTime::new(1250))
        .unwrap();
    assert_eq!(mapped.frame_in_pass(), FrameCount::new(12_250));
    assert_eq!(mapped.tick(), ClipTick::new(490));
    player.interrupt().unwrap();
}

#[test]
fn loop_clock_custom_sub_window_and_anchor_respect_real_tempo_changes_and_rate_mismatch() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    // Anchor = 960, sub-window = [960, 1920) -> song ticks [1920, 2880).
    // Default tempo 120 BPM; step to 240 BPM at song tick 2400 (mid-window!).
    let (service, _, _) = open_subtractive_service_with_changes(
        120.0,
        3840,
        vec![TempoChange {
            at: SongTick::new(2400),
            bpm: TempoBpm::try_from(240.0).unwrap(),
            shape: TempoShape::Step,
        }],
    );
    let snap = service.read().snapshot().clone();
    let window = PatternLoopWindow::new(ClipTick::new(960), ClipTick::new(1920)).unwrap();
    let clock = LoopClock::prepare(&snap, rate, SongTick::new(960), window).unwrap();

    // Verify against independent reference TempoMap:
    // First half [1920, 2400) = 480 ticks @ 120 BPM = 12,000 frames.
    // Second half [2400, 2880) = 480 ticks @ 240 BPM = 6,000 frames.
    // Total loop_frames = 18,000 frames!
    let ref_map = TempoMap::new(
        Bpm::new(120.0).unwrap(),
        &[EngineTempoChange::step(
            MusicalTick::new(2400),
            Bpm::new(240.0).unwrap(),
        )],
        perty_engine::quantities::SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let ref_len = ref_map
        .position_of(MusicalTick::new(2880))
        .unwrap()
        .as_u64()
        - ref_map
            .position_of(MusicalTick::new(1920))
            .unwrap()
            .as_u64();
    assert_eq!(clock.loop_frames(), FrameCount::new(ref_len));
    assert_eq!(clock.loop_frames(), FrameCount::new(18_000));

    // Frame 12,000 is the exact tempo change point -> local tick 1440.
    let at_change = clock.map_input_timestamp(SampleTime::new(12_000)).unwrap();
    assert_eq!(at_change.tick(), ClipTick::new(1440));
    // Frame 15,000 is halfway through the 240 BPM half -> local tick 1440 + 240 = 1680!
    let in_fast_half = clock.map_input_timestamp(SampleTime::new(15_000)).unwrap();
    assert_eq!(in_fast_half.tick(), ClipTick::new(1680));

    // Mismatched DeviceSampleRate vs TempoMap rate is explicitly refused!
    assert!(
        LoopClock::from_tempo_map(
            ref_map,
            DeviceSampleRate::new(44_100).unwrap(),
            SongTick::new(960),
            window,
        )
        .is_err()
    );

    // Final half-tick of pass 0 keeps `(capture_pass=0, frame_in_pass=17_999)` exact while
    // wrapping `(projected_pass=1, tick=window.start)` with positive `frame_error`!
    let near_end_mapped = clock.map_input_timestamp(SampleTime::new(17_999)).unwrap();
    assert_eq!(near_end_mapped.capture_pass(), LoopPassIndex::ZERO);
    assert_eq!(near_end_mapped.frame_in_pass(), FrameCount::new(17_999));
    assert_eq!(near_end_mapped.projected_pass(), LoopPassIndex::new(1));
    assert_eq!(near_end_mapped.tick(), ClipTick::new(960));
    assert_eq!(near_end_mapped.frame_error(), FrameDelta::new(1));
}
