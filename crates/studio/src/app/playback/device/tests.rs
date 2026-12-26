use super::*;
#[test]
#[cfg(target_os = "linux")]
fn queued_retrigger_retains_the_first_backend_error_after_retirement() -> Result<(), JobError> {
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    enum Failure {
        Playing,
        Closing,
        Timeout,
    }
    for failure in [Failure::Playing, Failure::Closing, Failure::Timeout] {
        let gate = Arc::new(Gate::default());
        let lease = Lease::acquire(gate.clone())?;
        let (producer, _consumer) = lease.frames.clone().split();
        let (mut faults, errors) = lease.faults.clone().split();
        let mut device = Device {
            stream: None,
            producer,
            errors,
            gate: gate.clone(),
            generation: Generation::FIRST,
            rate: DeviceSampleRate::DVD_QUALITY,
            render_ahead: RenderAheadPolicy::for_period(REQUESTED_PERIOD)?,
            playing: true,
            progress: None,
            _lease: lease,
        };
        for message in ["device removed", "late shutdown error"] {
            assert!(
                faults
                    .try_push(cpal::Error::with_message(
                        cpal::ErrorKind::DeviceNotAvailable,
                        message
                    ))
                    .is_ok()
            );
        }
        drop(faults);
        match failure {
            Failure::Playing => {
                gate.fault();
                assert!(
                    device
                        .healthy()
                        .unwrap_err()
                        .to_string()
                        .contains("device removed")
                );
            }
            Failure::Closing => gate.fault(),
            Failure::Timeout => {
                assert!(device.timeout().to_string().contains("device removed"))
            }
        }
        assert!(
            device
                .finish()
                .unwrap_err()
                .to_string()
                .contains("device removed")
        );
        assert!(gate.failed());
        let Err(reason) = Device::open(gate, Generation::FIRST) else {
            panic!("reopened a failed output");
        };
        assert!(reason.to_string().contains("device removed"));
    }
    Ok(())
}

#[test]
fn quarantine_blocks_reopen_after_overflow_or_unconfirmed_exit()
-> Result<(), crate::document::Error> {
    // Quarantine is permanent. Exercise each path in a fresh test process.
    const CASE: &str = "PERTYLIZER_TEST_QUARANTINE";
    let Some(case) = std::env::var_os(CASE) else {
        for mode in ["overflow", "late"] {
            let output = std::process::Command::new(std::env::current_exe()?)
                .env(CASE, mode)
                .arg("quarantine_blocks_reopen_after_overflow_or_unconfirmed_exit")
                .output()?;
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
        }
        return Ok(());
    };
    let gate = Arc::new(Gate::default());
    let lease = Lease::acquire(gate.clone())?;
    let late = (case == "late").then(|| lease.token.clone());
    if late.is_none() {
        let (mut faults, _errors) = lease.faults.clone().split();
        for _ in 0..FAULTS.get() {
            queue_fault(
                &gate,
                &mut faults,
                cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable),
            );
        }
        assert!(!gate.overflowed());
        queue_fault(
            &gate,
            &mut faults,
            cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable),
        );
        assert!(gate.overflowed());
    }
    drop(lease);
    drop(late);
    assert!(gate.failed());
    assert_eq!(shutdown_warning(), Some(DISABLED));
    assert!(
        Lease::acquire(Arc::default())
            .err()
            .ok_or("reopened")?
            .to_string()
            .contains(DISABLED)
    );
    Ok(())
}

#[test]
fn retries_rejected_periods_with_fresh_queues_until_a_supported_rate_opens() -> Result<(), JobError>
{
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let range = SupportedStreamConfigRange::new(
        2,
        44100,
        48000,
        cpal::SupportedBufferSize::Unknown,
        SampleFormat::F32,
    );
    let mut attempts = Vec::new();
    let gate = Arc::new(Gate::default());
    let target = negotiate(
        Lease::acquire(gate.clone())?,
        &[range, range],
        |lease, config| {
            assert!(Arc::ptr_eq(&lease.gate, &gate));
            attempts.push((config.sample_rate, config.buffer_size));
            match config.buffer_size {
                cpal::BufferSize::Fixed(_) => Err(error("Rejected fixed period")),
                cpal::BufferSize::Default if config.sample_rate == 48000 => {
                    preload(FrameCount::new(4096))
                }
                cpal::BufferSize::Default => preload(FrameCount::new(256)),
            }
        },
    )?;
    assert_eq!(target, FrameCount::new(768));
    assert_eq!(
        attempts,
        [
            (48000, cpal::BufferSize::Default),
            (48000, cpal::BufferSize::Fixed(256)),
            (44100, cpal::BufferSize::Default)
        ]
    );
    let mut tries = 0;
    let result = negotiate(Lease::acquire(gate.clone())?, &[range], |lease, _| {
        tries += 1;
        lease.gate.record_failure(|| "device removed".to_owned());
        Err::<(), _>(error("Build failed"))
    });
    assert!(result.unwrap_err().to_string().contains("device removed"));
    assert_eq!(tries, 1);
    Ok(())
}

#[test]
fn skips_oversized_periods_and_clamps_the_requested_period() -> Result<(), JobError> {
    let config = |rate, min, max| {
        SupportedStreamConfigRange::new(
            2,
            rate,
            rate,
            cpal::SupportedBufferSize::Range { min, max },
            SampleFormat::F32,
        )
    };
    let large = config(48000, 4096, 8192);
    let cases = [large, config(44100, 0, 0), config(96000, 512, 1024)];
    assert!(candidates(&cases[..2]).is_err());
    let selected = candidates(&cases)?[0];
    assert_eq!(selected.sample_rate, 96000);
    assert_eq!(selected.buffer_size, cpal::BufferSize::Fixed(512));
    let selected = candidates(&[large, config(48000, 64, 128)])?[0];
    assert_eq!(selected.buffer_size, cpal::BufferSize::Fixed(128));
    Ok(())
}

#[test]
fn refuses_unsupported_devices_and_prefers_48k() {
    let config = |channels, rate, format| {
        SupportedStreamConfigRange::new(
            channels,
            rate,
            rate,
            cpal::SupportedBufferSize::Unknown,
            format,
        )
    };
    let cases = [
        config(1, 48000, SampleFormat::F32),
        config(2, 48000, SampleFormat::I16),
        config(2, 11025, SampleFormat::F32),
        config(2, 44100, SampleFormat::F32),
        config(2, 48000, SampleFormat::F32),
    ];
    assert!(candidates(&cases[..3]).is_err());
    assert_eq!(candidates(&cases[..4]).unwrap()[0].sample_rate, 44100);
    assert_eq!(candidates(&cases).unwrap()[0].sample_rate, 48000);
}

#[test]
#[ignore = "opens the default stereo output with silent samples"]
fn silent_device_smoke() -> Result<(), JobError> {
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let mut generation = Generation::FIRST;
    for _ in 0..3 {
        let gate = Arc::new(Gate::default());
        let mut device = Device::open(gate.clone(), generation)?;
        let started = Instant::now();
        let mut first = None;
        for _ in 0..200 {
            device.publish(&[0.; BLOCK * 2])?;
            if device.playing && first.is_none() {
                first = Some(started.elapsed());
            }
        }
        device.healthy()?;
        eprintln!(
            "rate={:?} queue={:?} first drain={first:?} elapsed={:?} missing={:?}",
            device.rate,
            device.drain_margin(),
            started.elapsed(),
            gate.missing()
        );
        assert!(first.is_some());
        gate.cancel();
        drop(device);
        assert!(!BUSY.load(Ordering::Acquire));
        generation = generation.next().ok_or(JobError::State)?;
    }
    let fault = Arc::new(Gate::default());
    let mut device = Device::open(fault.clone(), generation)?;
    for _ in 0..32 {
        device.publish(&[0.; BLOCK * 2])?;
    }
    fault.fault();
    assert!(device.publish(&[0.; BLOCK * 2]).is_err());
    drop(device);
    assert!(!BUSY.load(Ordering::Acquire));
    let crashed = Arc::new(Gate::default());
    let mut device = Device::open(crashed.clone(), generation.next().ok_or(JobError::State)?)?;
    for _ in 0..32 {
        device.publish(&[0.; BLOCK * 2])?;
    }
    let exit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _output = device;
        panic!("simulated preview worker failure");
    }));
    assert!(exit.is_err());
    assert_eq!(crashed.reason(), Some(WORKER_FAILED));
    assert!(!BUSY.load(Ordering::Acquire));
    Ok(())
}

#[test]
fn render_ahead_adapts_up_on_low_water_and_slow_blocks_and_recovers_on_healthy_streak()
-> Result<(), JobError> {
    assert_eq!(BLOCK_FRAMES.as_u64(), 256);
    assert_eq!(BLOCK_FRAMES.as_u64() % 64, 0);

    let block_period = Duration::from_secs_f64(256.0 / 48_000.0);
    let mut policy = RenderAheadPolicy::for_period(FrameCount::new(256))?;
    assert_eq!(policy.startup_target(), FrameCount::new(768));
    assert_eq!(policy.steady_target(), FrameCount::new(768));
    assert_eq!(policy.low_water_events(), EventCount::NONE);

    // Slow block (>= 70% of budget) steps steady target up by one block.
    policy.observe_block(
        true,
        Duration::from_micros(4_200),
        block_period,
        FrameCount::new(512),
        FrameCount::ZERO,
    );
    assert_eq!(policy.steady_target(), FrameCount::new(1024));
    assert_eq!(policy.low_water_events(), EventCount::NONE);

    // Low-water dip (< period) steps up again and counts a low-water event.
    policy.observe_block(
        true,
        Duration::from_micros(1_500),
        block_period,
        FrameCount::new(128),
        FrameCount::ZERO,
    );
    assert_eq!(policy.steady_target(), FrameCount::new(1280));
    assert_eq!(policy.low_water_events(), EventCount::measured(1));

    // Underrun jumps by two blocks and stays capped below CAPACITY - BLOCK_FRAMES.
    let mut missing = 256_u64;
    for _ in 0..8 {
        policy.observe_block(
            true,
            Duration::from_micros(6_000),
            block_period,
            FrameCount::ZERO,
            FrameCount::new(missing),
        );
        missing += 256;
    }
    assert_eq!(policy.steady_target(), FrameCount::new(2048));
    assert!(
        policy.steady_target().as_u64() + BLOCK_FRAMES.as_u64() <= CAPACITY.as_u64(),
        "adapted target must never risk overflowing ring capacity"
    );

    // Sustained healthy blocks gradually step back down to startup_target and stop there.
    for _ in 0..(HEALTHY_STEP_DOWN_BLOCKS * 10) {
        policy.observe_block(
            true,
            Duration::from_micros(1_000),
            block_period,
            policy.steady_target(),
            FrameCount::new(missing),
        );
    }
    assert_eq!(policy.steady_target(), policy.startup_target());
    Ok(())
}

#[test]
fn simulated_consumer_with_variable_callbacks_and_stall_recovers_without_overflow()
-> Result<(), JobError> {
    // Discrete-event simulation at 48 kHz where variable-sized audio callbacks fire
    // independently on their own real-time clock while the producer renders blocks
    // with realistic elapsed durations and one transient 20 ms stall (e.g. a
    // structural replacement crossfade). Compares fixed startup buffering against
    // adaptive render-ahead on the exact same workload.
    fn run_workload(
        adaptive: bool,
    ) -> Result<(FrameCount, FrameCount, FrameCount, EventCount), JobError> {
        const RATE_HZ: u64 = 48_000;
        let block_period = Duration::from_secs_f64(BLOCK as f64 / RATE_HZ as f64);
        let mut policy = RenderAheadPolicy::for_period(FrameCount::new(256))?;
        let gate = Arc::new(Gate::default());
        let ring = Arc::new(HeapRb::<Frame>::new(
            CAPACITY.as_usize().ok_or(JobError::State)?,
        ));
        let (mut producer, mut consumer) = ring.split();
        let callback_sizes = [128_usize, 256, 320, 192];
        let mut cb_index = 0_usize;
        let mut playing = false;
        let mut peak_target = policy.steady_target();
        let mut producer_us = 0_u64;
        let mut next_cb_us = 0_u64;

        for block_idx in 0..420_usize {
            // Blocks 6..=10 simulate heavy load (~80% budget) that primes adaptive
            // headroom; block 15 injects a 20 ms stall; blocks 16..420 are steady
            // ~37% budget so adaptation recovers back to startup latency.
            let render_us = match block_idx {
                6..=10 => 4_300,
                15 => 20_000,
                _ => 2_000,
            };
            producer_us += render_us;

            // Drain every independent audio callback due while the producer rendered.
            while playing && next_cb_us <= producer_us {
                let frames = callback_sizes[cb_index % callback_sizes.len()];
                cb_index += 1;
                let mut out = vec![0.0_f32; frames * 2];
                gate.fill(&mut out, || consumer.try_pop());
                next_cb_us += (frames as u64 * 1_000_000) / RATE_HZ;
            }

            let queued_before =
                FrameCount::new(u64::try_from(producer.occupied_len()).unwrap_or(0));
            if adaptive {
                policy.observe_block(
                    playing,
                    Duration::from_micros(render_us),
                    block_period,
                    queued_before,
                    gate.missing(),
                );
                peak_target = peak_target.max(policy.steady_target());
            }

            for _ in 0..BLOCK {
                producer
                    .try_push(Frame {
                        generation: Generation::FIRST,
                        stereo: [0.25, -0.25],
                    })
                    .map_err(|_| playback_error("ring overflow"))?;
            }

            let startup = policy.startup_target().as_usize().ok_or(JobError::State)?;
            if !playing && producer.occupied_len() >= startup {
                gate.start(Generation::FIRST);
                playing = true;
                next_cb_us = producer_us;
            }

            let threshold = if adaptive && playing {
                policy.steady_target().as_usize().ok_or(JobError::State)?
            } else {
                startup
            };
            // Pace producer until independent callbacks drain below the active target.
            while playing && producer.occupied_len() >= threshold {
                producer_us = producer_us.max(next_cb_us);
                let frames = callback_sizes[cb_index % callback_sizes.len()];
                cb_index += 1;
                let mut out = vec![0.0_f32; frames * 2];
                gate.fill(&mut out, || consumer.try_pop());
                next_cb_us += (frames as u64 * 1_000_000) / RATE_HZ;
            }
        }
        Ok((
            gate.missing(),
            peak_target,
            policy.steady_target(),
            policy.low_water_events(),
        ))
    }

    let (fixed_missing, _, _, _) = run_workload(false)?;
    assert!(
        fixed_missing > FrameCount::ZERO,
        "control falsifier: fixed 16 ms preload must underrun during the 20 ms stall"
    );

    let (adaptive_missing, peak_target, final_target, _) = run_workload(true)?;
    assert_eq!(
        adaptive_missing,
        FrameCount::ZERO,
        "adaptive render-ahead must absorb the 20 ms stall with zero missing frames"
    );
    assert!(
        peak_target > MIN_AHEAD,
        "heavy load must raise steady_target above startup_target"
    );
    assert_eq!(
        final_target, MIN_AHEAD,
        "sustained healthy variable callbacks must recover back to startup_target"
    );
    Ok(())
}

// ADR-0063 relies on implementation details of these versions.
// Review the callback slice, join and ring ownership before updating.
#[test]
fn alsa_period_and_retirement_evidence_matches_locked_dependencies() {
    let lock = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"));
    for (name, version) in [("cpal", "0.18.2"), ("ringbuf", "0.6.1")] {
        let marker = format!("name = \"{name}\"\n");
        let versions: Vec<_> = lock
            .split("[[package]]")
            .filter_map(|entry| entry.trim_start().strip_prefix(&marker)?.lines().next())
            .collect();
        assert_eq!(
            versions,
            [format!("version = \"{version}\"")],
            "Recheck Settings S2.0 for {name}"
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "opens the ALSA default, PipeWire and null sinks with silence"]
fn settings_endpoint_periods() -> Result<(), JobError> {
    use std::sync::atomic::AtomicUsize;
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let host = cpal::default_host();
    assert_eq!(host.id().name(), "ALSA");
    let mut default_opened = false;
    for device in host.output_devices().map_err(error)? {
        let id = device.id().map_err(error)?.to_string();
        if !matches!(id.as_str(), "alsa:default" | "alsa:pipewire" | "alsa:null") {
            continue;
        }
        let ranges = device
            .supported_output_configs()
            .map_err(error)?
            .collect::<Vec<_>>();
        let mut opened = false;
        for config in candidates(&ranges)? {
            let observed = Arc::new(AtomicUsize::new(0));
            let changed = Arc::new(AtomicBool::new(false));
            let gate = Arc::new(Gate::default());
            let lease = Lease::acquire(gate.clone())?;
            let (mut faults, mut errors) = lease.faults.clone().split();
            let fault = gate.clone();
            let observed_cb = observed.clone();
            let changed_cb = changed.clone();
            let result = device.build_output_stream(
                config,
                move |samples: &mut [f32], _| {
                    samples.fill(0.);
                    let previous = observed_cb.swap(samples.len(), Ordering::Relaxed);
                    if previous != 0 && previous != samples.len() {
                        changed_cb.store(true, Ordering::Relaxed);
                    }
                },
                move |err| queue_fault(&fault, &mut faults, err),
                None,
            );
            let stream = match result {
                Ok(stream) => stream,
                Err(reason) => {
                    eprintln!("{id} {config:?} rejected: {reason}");
                    continue;
                }
            };
            let period = stream.buffer_size().map_err(error)?;
            if let Err(reason) = preload(FrameCount::new(u64::from(period))) {
                eprintln!("{id} {config:?} rejected: {reason}");
                continue;
            }
            stream.play().map_err(error)?;
            std::thread::sleep(Duration::from_millis(120));
            drop(stream);
            remember_failure(&gate, &mut errors);
            eprintln!("{id} {config:?} {period} frames");
            assert!(!changed.load(Ordering::Acquire));
            assert!(!gate.failed(), "{:?}", gate.reason());
            assert_eq!(
                observed.load(Ordering::Acquire),
                usize::try_from(period).unwrap() * 2
            );
            opened = true;
        }
        assert!(opened, "No usable configuration on {id}");
        default_opened |= id == "alsa:default";
    }
    assert!(default_opened, "Missing ALSA default");
    Ok(())
}

#[test]
fn explicit_output_never_falls_back() -> Result<(), JobError> {
    let range = SupportedStreamConfigRange::new(
        2,
        44100,
        48000,
        cpal::SupportedBufferSize::Range { min: 128, max: 512 },
        SampleFormat::F32,
    );
    let output = Output {
        rate: Rate::Hz44100,
        period: Period::Frames128,
        ..Output::default()
    };
    let options = negotiate::choices(&[range], output)?;
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].sample_rate, 44100);
    assert_eq!(options[0].buffer_size, cpal::BufferSize::Fixed(128));
    assert!(
        negotiate::choices(
            &[range],
            Output {
                rate: Rate::Hz96000,
                ..output
            }
        )
        .is_err()
    );
    assert!(
        negotiate::choices(
            &[range],
            Output {
                period: Period::Frames64,
                ..output
            }
        )
        .is_err()
    );
    Ok(())
}
