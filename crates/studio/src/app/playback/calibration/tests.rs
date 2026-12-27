#[cfg(target_os = "linux")]
mod mixer;
use super::super::settings::Endpoint;
use super::*;

#[test]
fn candidates_keep_the_endpoint_and_only_test_advertised_pairs() {
    let request = Output {
        endpoint: Endpoint::PipeWire,
        ..Output::default()
    };
    let fast = Output {
        rate: Rate::Hz44100,
        period: Period::Frames128,
        ..request
    };
    let preferred = Output {
        rate: Rate::Hz48000,
        ..fast
    };
    let slower = Output {
        period: Period::Frames256,
        ..preferred
    };
    let other = Output {
        endpoint: Endpoint::System,
        period: Period::Frames512,
        ..preferred
    };
    assert_eq!(
        candidates(request, &[other, slower, fast, preferred, fast]),
        [preferred, fast, slower]
    );
    assert!(candidates(request, &[other, request]).is_empty());
}

#[test]
fn rejects_late_blocks_lost_frames_and_insufficient_headroom() {
    let load = Load::default();
    let period = Duration::from_millis(10);
    for _ in 0..100 {
        load.record(Duration::from_millis(7), period);
    }
    let passing = load.read(FrameCount::ZERO).unwrap();
    assert!(stable(&passing));
    assert!(!stable(&load.read(FrameCount::new(1)).unwrap()));
    assert!(!stable(&LoadReading {
        most: None,
        ..passing
    }));
    assert!(!stable(&LoadReading {
        most: Some(75),
        ..passing
    }));
    load.record(Duration::from_millis(11), period);
    assert!(!stable(&load.read(FrameCount::ZERO).unwrap()));
}

#[test]
fn cancellation_precedes_device_discovery() {
    let gate = Gate::default();
    gate.cancel();
    assert!(matches!(run(&gate), Err(JobError::State)));
}

#[test]
fn bundled_arrangement_has_a_real_synth_workload() -> Result<(), JobError> {
    let project = example()?;
    for rate in [Rate::Hz44100, Rate::Hz48000] {
        let rate = rate.value().ok_or(JobError::State)?;
        let mut plan = ArrangementPlayback::prepare(&project, rate)?;
        let mut block = [0.; BLOCK * 2];
        let mut signal = false;
        for _ in 0..(2 * u64::from(rate.as_u32())).div_ceil(BLOCK_FRAMES.as_u64()) {
            let _progress = plan.render(&mut block, true)?;
            assert!(block.iter().all(|n| n.is_finite()));
            signal |= block.iter().any(|n| *n != 0.);
        }
        plan.stop()?;
        assert!(signal);
    }
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "runs silent real-time trials on the local default output"]
fn silent_performance_test() -> Result<(), JobError> {
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let gate = Gate::default();
    let report = run(&gate)?;
    eprintln!(
        "{}\nRecommendation: {:?}",
        report.details, report.recommendation
    );
    assert!(report.details.contains("mean "));
    assert!(device::available());
    Ok(())
}

#[test]
fn cancellation_reaches_the_active_trial_and_suppresses_results() {
    let parent = Gate::default();
    let mut attempts = 0;
    let request = Output {
        rate: Rate::Hz48000,
        period: Period::Frames256,
        ..Output::default()
    };
    let result = evaluate(&parent, vec![request, request], |request| {
        attempts += 1;
        let trial = parent.trial(request);
        trial.admit(BLOCK_FRAMES);
        trial.start(Generation::FIRST);
        parent.cancel();
        assert!(trial.cancelled());
        let mut samples = [1.; BLOCK * 2];
        trial.callback(&mut samples, || panic!("cancelled callback read audio"));
        assert!(samples.iter().all(|sample| *sample == 0.));
        Err(JobError::State)
    });
    assert!(result.is_err());
    assert_eq!(attempts, 1);
}

#[test]
fn a_recommendation_requires_a_successful_repeat() -> Result<(), JobError> {
    let load = Load::default();
    load.record(Duration::from_millis(1), Duration::from_millis(5));
    let good = load.read(FrameCount::ZERO).unwrap();
    let first = Output {
        rate: Rate::Hz48000,
        period: Period::Frames128,
        ..Output::default()
    };
    let second = Output {
        period: Period::Frames256,
        ..first
    };
    let mut order = Vec::new();
    let parent = Gate::default();
    let result = evaluate(&parent, vec![first, second], |request| {
        let phase = parent.details.lock().unwrap().clone();
        let prefix = match order.len() {
            0 => "Testing 1 of 2",
            1 => "Testing 2 of 2",
            _ => "Confirming",
        };
        assert!(phase.starts_with(prefix));
        assert!(phase.contains(&request.period.label()));
        order.push(request);
        if order.len() == 3 {
            return Err(JobError::State);
        }
        Ok(good)
    })?;
    assert_eq!(order, [first, second, first, second]);
    assert_eq!(result.recommendation, Some(second));
    let result = evaluate(&Gate::default(), vec![first], |_| Err(JobError::State))?;
    assert!(result.recommendation.is_none());
    Ok(())
}
