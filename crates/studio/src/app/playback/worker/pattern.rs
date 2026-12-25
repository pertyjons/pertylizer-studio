//! Renders a looping pattern.
use super::*;

pub(super) fn pattern(
    press: &Arc<Press>,
    sequence: &super::super::sequence::Sequence,
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    mut plan: PatternLoopPlayback,
    mut device: Option<Device>,
    ui: &UiSender<Report>,
    analysis: &crate::app::analyze::Input,
) -> Result<(), JobError> {
    use super::super::sequence::Cursor;
    use perty_engine::time::FrameCount;
    let rate = device
        .as_ref()
        .map_or(DeviceSampleRate::DVD_QUALITY, |sink| sink.rate);
    let mut observation = analysis.transport(&mut plan, rate, "Pattern");
    let report = |event| Report {
        press: press.clone(),
        event,
    };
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
    while !press.stopped() && !ui.is_closed() {
        press
            .controls
            .submit(|t, v| plan.set_parameter(t, v), &mut batch)?;
        cursor.render(sequence, &mut plan, &mut buffer)?;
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
            paint = Instant::now() + Duration::from_millis(32);
        }
        if device.is_none() {
            deadline = (deadline + period).max(Instant::now());
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
    }
    drop(device);
    plan.interrupt()
}
