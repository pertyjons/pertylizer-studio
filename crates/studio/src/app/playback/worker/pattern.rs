//! Renders a looping pattern.
use super::super::metronome::Metronome;
use super::super::sequence::{Cursor, Sequence};
use super::*;
use perty_engine::time::FrameCount;
use std::sync::atomic::Ordering;

pub(super) fn pattern(
    press: &Arc<Press>,
    sequence: &Sequence,
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    mut plan: PatternLoopPlayback,
    mut device: Option<Device>,
    ui: &UiSender<Report>,
    analysis: &crate::app::analyze::Input,
) -> Result<(), JobError> {
    let rate = device
        .as_ref()
        .map_or(DeviceSampleRate::DVD_QUALITY, |sink| sink.rate);
    let mut observation = analysis.transport(&mut plan, rate, "Pattern");
    let report = |event| Report {
        press: press.clone(),
        event,
    };
    let mut metronome = Metronome::new(plan.clock())?;
    let mut cursor = Cursor::new(snapshot);
    cursor.warnings.schedule(plan.diagnostics());
    let prepared = Event::Prepared(
        rate,
        plan.live_targets().cloned().collect(),
        plan.parameter_warning().map(str::to_owned),
    );
    if !send(ui, report(prepared)) {
        return plan.interrupt();
    }
    let mut buffer = [0.; super::super::device::BLOCK * 2];
    let period = Duration::from_secs_f64(
        f64::from(u32::try_from(super::super::device::BLOCK).map_err(|_| JobError::State)?)
            / rate.as_f64(),
    );
    let mut deadline = Instant::now();
    let mut paint = deadline;
    let mut announced = None;
    let mut started = false;
    let mut batch = Vec::new();
    let mut run = || -> Result<(), JobError> {
        while !press.stopped() && !ui.is_closed() {
            press
                .controls
                .submit(|t, v| plan.set_parameter(t, v), &mut batch)?;
            if started && let Some(arm) = sequence.take_arm()? {
                cursor.arm(arm, &mut plan, sequence.id());
            }
            let first = plan.clock().rendered_frames();
            let began = Instant::now();
            cursor.render(sequence, &mut plan, &mut buffer)?;
            press.load.record(began.elapsed(), period);
            let counting = cursor
                .recording
                .as_ref()
                .is_some_and(|active| active.counting_in(first));
            metronome.mix(
                &mut buffer,
                block_start(plan.clock())?,
                counting || sequence.click.load(Ordering::Acquire),
            );
            if cursor.sought
                && let Some(clock) = &observation
            {
                clock.discontinuity();
            }
            if press.stopped() {
                break;
            }
            let queued = if let Some(sink) = &mut device {
                sink.publish(&buffer)?;
                sink.queued()?
            } else {
                FrameCount::ZERO
            };
            if let Some(clock) = &mut observation {
                clock.advance(super::super::device::BLOCK_FRAMES, queued, false);
            }
            let _tick = Cursor::consumed(&mut plan, queued)?;
            if cursor.recording.is_some() {
                if sequence.take_disarm() {
                    cursor.finish(&mut plan, "")?;
                } else if !plan.is_recording_armed() {
                    cursor.finish(&mut plan, "All passes are used. Recording stopped")?;
                }
            }
            let at = plan.clock().audible_position()?;
            sequence.played.advance(plan.clock().consumed_frames());
            while let Some(heard) = cursor.heard() {
                match ui.send(report(Event::Heard(heard))) {
                    Ok(()) => cursor.heard_delivered(),
                    // Retry on the next block. The loop condition ends a closed UI.
                    Err(SendError::Full(_) | SendError::Closed(_)) => break,
                }
            }
            let confirmed = live_edit::applied(|t| plan.applied_parameter(t), &batch)?;
            if let Some(committed) = confirmed.latest_committed {
                press.controls.record_committed(committed);
            }
            if let Some(latest) = confirmed.latest
                && press.controls.acknowledge(latest)?
                && !send(ui, report(Event::Applied))
            {
                break;
            }
            if !started && device.as_ref().is_none_or(Device::playing) {
                started = true;
                sequence.played.start();
                if !send(
                    ui,
                    report(Event::Rendering(
                        plan.voices(),
                        device.as_ref().map(|d| d.rate),
                    )),
                ) {
                    break;
                }
            }
            let revision = plan.snapshot_revision();
            if announced != Some(revision) || !cursor.warnings.is_empty() {
                // Every status replaces the previous text. Include persistent limits
                // when a transient monitor warning arrives on the same revision.
                cursor.warnings.schedule(plan.diagnostics());
                let warnings = match (plan.parameter_warning(), cursor.warnings.summary()) {
                    (Some(parameter), Some(message)) => Some(format!("{parameter} · {message}")),
                    (Some(parameter), None) => Some(parameter.to_owned()),
                    (None, message) => message,
                };
                match ui.send(report(Event::Bar(revision, warnings))) {
                    Ok(()) => {
                        announced = Some(revision);
                        cursor.warnings = Default::default();
                    }
                    Err(SendError::Full(_)) => {} // Retry with accumulated warnings on the next block.
                    Err(SendError::Closed(_)) => break,
                }
            }
            if Instant::now() >= paint
                && let Some(at) = at
            {
                match ui.send(report(Event::PatternPosition(
                    sequence.id(),
                    at.pass(),
                    at.tick(),
                ))) {
                    Ok(()) | Err(SendError::Full(_)) => {}
                    Err(SendError::Closed(_)) => break,
                }
                if let Some(active) = &cursor.recording
                    && let Some(live) = active.live(&plan, sequence.id())?
                {
                    match ui.send(report(Event::Recording(live))) {
                        Ok(()) | Err(SendError::Full(_)) => {}
                        Err(SendError::Closed(_)) => break,
                    }
                }
                paint = Instant::now() + Duration::from_millis(32);
            }
            if device.is_none() {
                deadline = (deadline + period).max(Instant::now());
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            }
        }
        Ok(())
    };
    let ended = run();
    // Whatever ended the loop, the keys recorded so far are kept.
    let kept = cursor.finish(
        &mut plan,
        if ended.is_err() {
            "Playback failed. The take ends there"
        } else {
            ""
        },
    );
    drop(sequence.take_arm()?);
    drop(device);
    let closed = plan.interrupt();
    ended.and(kept).and(closed)
}

/// Where the block that was just rendered begins within a pass.
fn block_start(clock: &perty_render::owned_patch::jobs::LoopClock) -> Result<FrameCount, JobError> {
    let length = clock.loop_frames().as_u64().max(1);
    let block = super::super::device::BLOCK_FRAMES.as_u64() % length;
    let end = clock.producer_position()?.frame_in_pass().as_u64();
    Ok(FrameCount::new((end + length - block) % length))
}
