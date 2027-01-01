//! One cold render owner per document. Device callbacks consume only queued stereo frames.
mod pattern;
use super::super::keyboard::note_name;
use super::{
    Event, Press, Report, Request, Source, device::Device, live_edit, output::Generation, sequence,
};
use pattern::pattern;
use pert_ui::{SendError, UiSender};
use perty_core::units::DeviceSampleRate;
use perty_project::authoring::revision::ProjectRevision;
use perty_render::owned_patch::jobs::JobError;
use perty_render::owned_patch::jobs::{
    PatternLoopPlayback,
    audition::{Audition, CutoffControls},
};
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

mod transport;

pub(super) fn chord_edge(
    plan: &mut Audition,
    channel: perty_core::midi::MidiChannel,
    key: perty_core::midi::MidiNote,
    velocity: Option<perty_project::notes::NoteVelocity>,
) -> Result<Option<String>, JobError> {
    let Some(velocity) = velocity else {
        plan.drop_channel_key(channel, key)?;
        return Ok(None);
    };
    let Some(byte) =
        perty_render::owned_patch::jobs::MidiVelocityByte::from_note_velocity(velocity)
    else {
        return Ok(Some(format!(
            "{} is silent · zero velocity",
            note_name(key)
        )));
    };
    Ok(plan
        .add_channel_key(channel, key, byte)
        .err()
        .map(|reason| format!("{} is silent · {reason}", note_name(key))))
}

fn send(ui: &UiSender<Report>, mut report: Report) -> bool {
    loop {
        match ui.send(report) {
            Ok(()) => return true,
            Err(SendError::Closed(_)) => return false,
            Err(SendError::Full(pending)) => {
                if pending.press.stopped() {
                    return false;
                }
                report = pending;
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

struct Tail {
    owner: Arc<Press>,
    has_preview: bool,
    revision: ProjectRevision,
    device: Option<Device>,
    plan: Audition,
}

impl Tail {
    fn can_reuse(&self, press: &Press) -> bool {
        matches!(press.source, Source::Key(..))
            && matches!(press.source, Source::Key(_, _, Some(_)))
                == matches!(self.owner.source, Source::Key(_, _, Some(_)))
            && !self.has_preview
            && self.owner.keys.reusable()
            && !self.owner.stopped()
            && self.owner.same_output(press)
            && self.owner.source.patch().map(|p| p.0) == press.source.patch().map(|p| p.0)
            && self.revision == press.revision
    }
}

pub(super) fn run(
    incoming: Receiver<Request>,
    ui: UiSender<Report>,
    input: crate::app::analyze::Input,
) {
    let mut generation = Some(Generation::FIRST);
    let mut next = None;
    let mut tail: Option<Tail> = None;
    while let Some(request) = next.take().or_else(|| incoming.recv().ok()) {
        let press = request.press;
        if press.stopped() {
            press.source.close("Playback stopped before recording");
            if let Some(Tail { plan, device, .. }) = tail.take() {
                drop(device);
                retire(plan);
            }
            continue;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let previous = tail.take();
            let (mut prepared, device, fresh) = match previous {
                Some(old) if old.can_reuse(&press) => {
                    let Tail {
                        mut plan, device, ..
                    } = old;
                    let Source::Key(_, key, velocity) = press.source else {
                        return Err(JobError::State);
                    };
                    let (channel, byte) = velocity.unwrap_or((
                        perty_core::midi::MidiChannel::CH1,
                        perty_render::owned_patch::jobs::MidiVelocityByte::MAX,
                    ));
                    plan.press_channel_key(channel, key, byte)?;
                    (plan, device, false)
                }
                incompatible => {
                    if let Some(Tail { plan, device, .. }) = incompatible {
                        drop(device);
                        plan.interrupt()?;
                    }
                    let device = if let Some(gate) = &press.output {
                        let id = generation.ok_or(JobError::Limit("output generations"))?;
                        generation = id.next();
                        Some(Device::open(gate.clone(), id)?)
                    } else {
                        None
                    };
                    let rate = device
                        .as_ref()
                        .map_or(DeviceSampleRate::DVD_QUALITY, |sink| sink.rate);
                    type Frame = (Option<super::SampleFrame>, [f32; 2]);
                    let frames: Option<Box<dyn Iterator<Item = Frame> + '_>> = match &press.source {
                        Source::Sample(preview) => Some(Box::new(
                            preview
                                .positioned(&request.snapshot, rate)?
                                .map(|(at, pair)| (Some(at), pair)),
                        )),
                        Source::Capture(clip) => {
                            Some(Box::new(clip.playback(rate).map(|pair| (None, pair))))
                        }
                        _ => None,
                    };
                    if let Some(mut frames) = frames {
                        let mut sink = device.ok_or(JobError::State)?;

                        let sample = match &press.source {
                            Source::Sample(preview) => Some(preview.id()),
                            _ => None,
                        };
                        let mut positions = std::collections::VecDeque::new();
                        let mut last = None;
                        let mut padding = rate.as_u32() / 4;
                        while !press.stopped() && padding > 0 {
                            let mut block = [0.; super::device::BLOCK * 2];
                            for out in block.as_chunks_mut::<2>().0 {
                                let (at, frame) = frames.next().unwrap_or_else(|| {
                                    padding = padding.saturating_sub(1);
                                    (None, [0.; 2])
                                });
                                *out = frame;
                                if sample.is_some() {
                                    positions.push_back(at);
                                }
                            }
                            sink.publish(&block)?;
                            if let Some(id) = sample {
                                // Mirror only the frames still waiting for the device. Silence
                                // after a one-shot clears the head before stream shutdown.
                                let queued = sink.queued()?.as_usize().ok_or(JobError::State)?;
                                let played =
                                    positions.len().checked_sub(queued).ok_or(JobError::State)?;
                                // A short hit can end in the same block in which it starts.
                                if played == 0 {
                                    continue;
                                }
                                let at = positions.drain(..played).rev().flatten().next();
                                if last != Some(at) {
                                    let report = Report {
                                        press: press.clone(),
                                        event: Event::SamplePosition(
                                            at.map(|frame| (id, frame)).into_iter().collect(),
                                        ),
                                    };
                                    match ui.send(report) {
                                        Ok(()) => last = Some(at),
                                        // A later position or the terminal report supersedes this one.
                                        Err(SendError::Full(_)) => {}
                                        Err(SendError::Closed(_)) => return Err(JobError::State),
                                    }
                                }
                            }
                        }
                        sink.finish()?;
                        if !press.stopped()
                            && !send(
                                &ui,
                                Report {
                                    press: press.clone(),
                                    event: Event::Finished,
                                },
                            )
                        {
                            return Err(JobError::State);
                        }
                        return Ok(None);
                    }
                    let Some((instrument, note)) = press.source.patch() else {
                        transport::play(&press, &request.snapshot, device, rate, &ui, &input)?;
                        return Ok(None);
                    };
                    if let Source::Pattern(_, _, sequence) = &press.source {
                        let plan = PatternLoopPlayback::prepare_pattern(
                            &request.snapshot,
                            sequence.id(),
                            instrument,
                            rate,
                        )?;
                        pattern(
                            &press,
                            sequence,
                            &request.snapshot,
                            plan,
                            device,
                            &ui,
                            &input,
                        )?;
                        return Ok(None);
                    }
                    let mut plan = Audition::prepare(
                        &request.snapshot,
                        instrument,
                        note,
                        rate,
                        CutoffControls::Available,
                    )?;
                    if press.stopped() {
                        return Ok(None);
                    }
                    if let Source::Key(_, _, Some((channel, velocity))) = press.source {
                        plan.press_channel(channel, velocity)?;
                    } else if let Source::MapKey(_, _, velocity) = press.source {
                        plan.press_at(velocity)?;
                    } else {
                        plan.press()?;
                    }
                    (plan, device, true)
                }
            };
            let clock = press
                .source
                .patch()
                .and_then(|(id, _)| {
                    request
                        .snapshot
                        .document()
                        .data()
                        .instruments
                        .iter()
                        .find(|i| i.id == id)
                })
                .and_then(|i| {
                    let rate = device
                        .as_ref()
                        .map_or(DeviceSampleRate::DVD_QUALITY, |s| s.rate);
                    input.key(
                        &mut prepared,
                        rate,
                        i.channel.id,
                        press.source.patch()?.1,
                        fresh,
                        format!(
                            "Instrument {} · channel {} · {}",
                            i.id.as_u64(),
                            i.channel.id.as_u64(),
                            press.source.label()
                        ),
                    )
                });
            render(&press, prepared, device, &incoming, &ui, clock)
        }));
        press.source.close(if press.stopped() {
            "Playback stopped before recording"
        } else {
            "Playback failed before recording began"
        });
        match result {
            Ok(Ok(Some((command, tail_plan)))) => {
                next = Some(command);
                tail = Some(tail_plan);
            }
            Ok(Ok(None)) => {}
            failure => {
                let reason = match failure {
                    Ok(Err(err)) => err.to_string(),
                    _ => super::device::WORKER_FAILED.to_owned(),
                };
                if !send(
                    &ui,
                    Report {
                        press,
                        event: Event::Failed(reason),
                    },
                ) && ui.is_closed()
                {
                    return;
                }
            }
        }
    }
}

fn retire(plan: Audition) {
    if let Err(error) = plan.interrupt() {
        // The gesture has been invalidated. Its UI may already be gone.
        eprintln!("Preview retirement failed: {error}");
    }
}

// Hardware consumption paces output. The device-free path uses a timed wait.
fn render(
    press: &Arc<Press>,
    mut plan: Audition,
    mut device: Option<Device>,
    incoming: &Receiver<Request>,
    ui: &UiSender<Report>,
    mut clock: Option<crate::app::analyze::Clock>,
) -> Result<Option<(Request, Tail)>, JobError> {
    let report = |event| {
        send(
            ui,
            Report {
                press: press.clone(),
                event,
            },
        )
    };
    let rate = device
        .as_ref()
        .map_or(DeviceSampleRate::DVD_QUALITY, |sink| sink.rate);
    if !report(Event::Prepared(
        rate,
        plan.live_targets().cloned().collect(),
        plan.cutoff_warning().map(str::to_owned),
    )) {
        drop(device);
        retire(plan);
        return Ok(None);
    }
    let mut batch = Vec::new();
    let mut revision = press.revision;
    const FRAMES: usize = super::device::BLOCK;
    const _: () = assert!(FRAMES > perty_engine::time::QUANTUM_FRAMES as usize);
    let mut buffer = [0.; FRAMES * 2];
    let mut heads = std::collections::VecDeque::new();
    let mut showing = false;
    let mut reported_release = false;
    let mut signal_seen = false;
    let mut started = false;
    let mut released = false;
    let mut quiet = Duration::ZERO;
    let mut tail_duration = Duration::ZERO;
    // A pad click has no physical key-up. Gate it by rendered time, then
    // use the ordinary release and tail handling, independent of keyboard Hold.
    let mut preview_gate =
        matches!(press.source, Source::MapKey(..)).then_some(Duration::from_secs(1));
    let mut initial_silence = Duration::ZERO;
    let mut temporary = std::collections::BTreeSet::new();
    let period = Duration::from_secs_f64(
        f64::from(u32::try_from(FRAMES).map_err(|_| JobError::State)?) / rate.as_f64(),
    );
    let mut reported_silence = false;
    let mut deadline = Instant::now();
    let mut told = deadline;

    loop {
        if press.stopped() || ui.is_closed() {
            drop(device);
            retire(plan);
            return Ok(None);
        }
        // Read first, so that no key pressed before the release is missed.
        let releasing = press.released() || preview_gate.is_some_and(|left| left.is_zero());
        if let Some(left) = &mut preview_gate {
            *left = left.saturating_sub(period);
        }
        let keys = press.keys.take()?;
        if !released {
            let mut refused = None;
            for step in keys {
                match step {
                    sequence::Step::Key(sequence::Input {
                        lane,
                        key,
                        velocity,
                        ..
                    }) => {
                        if let Some(reason) = chord_edge(
                            &mut plan,
                            lane.map_or(perty_core::midi::MidiChannel::CH1, |s| s.channel()),
                            key,
                            velocity,
                        )? {
                            refused = Some(reason);
                        }
                    }
                    sequence::Step::Expression(batch) => {
                        for message in batch {
                            if let Err(reason) = plan.expression(message) {
                                refused = Some(reason.to_string());
                            }
                        }
                    }
                    sequence::Step::ReleaseAll(_) => plan.release_keys()?,
                    sequence::Step::Overflow(_) => {
                        refused = Some("Too many keys · released all of them".to_owned());
                        plan.release_keys()?;
                    }
                    // A first key is never recorded.
                    #[cfg(any(test, target_os = "linux"))]
                    sequence::Step::Control(..) | sequence::Step::MidiLost => {
                        return Err(JobError::State);
                    }
                    sequence::Step::Stop => {}
                }
            }
            if let Some(reason) = refused
                && !report(Event::KeyRefused(reason))
            {
                drop(device);
                retire(plan);
                return Ok(None);
            }
            if releasing {
                plan.release_keys()?;
                released = true;
            }
        }
        let dials = press.controls.take()?;
        if let Some(snapshot) = press.controls.take_settings()? {
            plan.change_settings(&snapshot)?;
            revision = snapshot.revision();
            if !report(Event::SettingsTaken(snapshot)) {
                drop(device);
                retire(plan);
                return Ok(None);
            }
        }
        let sounding = plan.settings_revision();
        live_edit::Lane::submit(dials, sounding, |t, v| plan.set_parameter(t, v), &mut batch)?;
        let began = Instant::now();
        plan.render(&mut buffer)?;
        press.load.record(began.elapsed(), period);
        if press.stopped() {
            drop(device);
            retire(plan);
            return Ok(None);
        }
        if let Some(sink) = &mut device {
            sink.publish(&buffer)?;
        }
        if !plan.plan().prepared_sampler_maps().is_empty() {
            // Patch cursors are observable at render block boundaries. Wait for
            // the device to consume each block before showing its last position.
            let queued = match &device {
                Some(sink) => sink.queued()?.as_usize().ok_or(JobError::State)?,
                None => 0,
            };
            heads.push_back(plan.sample_positions().collect::<Vec<_>>());
            let played = heads.len().saturating_sub(queued.div_ceil(FRAMES));
            if let Some(at) = heads.drain(..played).next_back()
                && (showing || !at.is_empty())
            {
                let active = !at.is_empty();
                match ui.send(Report {
                    press: press.clone(),
                    event: Event::SamplePosition(at),
                }) {
                    Ok(()) => showing = active,
                    // Position updates may be coalesced without delaying audio.
                    Err(SendError::Full(_)) => {}
                    Err(SendError::Closed(_)) => return Ok(None),
                }
            }
        }
        if let Some(clock) = &mut clock {
            let queued = if let Some(sink) = &device {
                sink.queued()?
            } else {
                perty_engine::time::FrameCount::ZERO
            };
            clock.advance(super::device::BLOCK_FRAMES, queued, released);
        }
        let confirmed = live_edit::applied(|t| plan.applied_parameter(t), &batch)?;
        if let Some(committed) = confirmed.latest_committed {
            press.controls.record_committed(committed);
        }
        if let Some(latest) = confirmed.latest {
            for (publication, _) in &batch {
                if publication.edit.phase == live_edit::Phase::Preview {
                    temporary.insert(publication.edit.target.clone());
                } else {
                    temporary.remove(&publication.edit.target);
                }
            }
            revision = latest.edit.revision;
            if press.controls.acknowledge(latest)? && !report(Event::Applied) {
                drop(device);
                retire(plan);
                return Ok(None);
            }
        }
        if told.elapsed() >= Duration::from_millis(250) {
            told = Instant::now();
            // The next one says the same if the UI is busy.
            let _delivered = ui.send(Report {
                press: press.clone(),
                event: Event::Sounding,
            });
        }
        let signal = buffer.iter().any(|sample| *sample != 0.);
        signal_seen |= signal;
        if !started && signal_seen && device.as_ref().is_none_or(Device::playing) {
            started = true;
            if !report(Event::Rendering(
                plan.voices(),
                device.as_ref().map(|sink| sink.rate),
            )) {
                drop(device);
                retire(plan);
                return Ok(None);
            }
        }
        if !started && !released {
            initial_silence += period;
            if !reported_silence && initial_silence >= Duration::from_secs(1) {
                if !report(Event::Silent) {
                    drop(device);
                    retire(plan);
                    return Ok(None);
                }
                reported_silence = true;
            }
        }
        let settled = released && plan.released();
        if settled && !reported_release {
            if !report(Event::Released(signal_seen)) {
                return Ok(None);
            }
            reported_release = true;
        }
        if settled {
            tail_duration += period;
            if tail_duration >= Duration::from_secs(30) {
                // A disconnected UI no longer needs the terminal diagnostic.
                if let Some(sink) = device {
                    sink.finish()?;
                }
                if let Some(clock) = &clock {
                    clock.limit();
                }
                let _delivered = report(Event::TailLimit);
                return Ok(None);
            }
            quiet = if signal {
                Duration::ZERO
            } else {
                quiet + period
            };
            if quiet >= Duration::from_secs(1) {
                // A disconnected UI has no remaining gesture to clear.
                if let Some(sink) = device {
                    sink.finish()?;
                }
                if let Some(clock) = &clock {
                    clock.finish();
                }
                let _delivered = report(Event::Finished);
                return Ok(None);
            }
        }
        deadline = (deadline + period).max(Instant::now());
        let wait = if device.is_some() {
            Duration::ZERO
        } else {
            deadline.saturating_duration_since(Instant::now())
        };
        if settled {
            match incoming.recv_timeout(wait) {
                Ok(command) => {
                    return Ok(Some((
                        command,
                        Tail {
                            owner: press.clone(),
                            // Never let an uncommitted value leak into a new press.
                            has_preview: !temporary.is_empty(),
                            revision,
                            device,
                            plan,
                        },
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
        } else if device.is_none() {
            std::thread::sleep(wait);
        }
    }
}

#[cfg(test)]
mod tests;
