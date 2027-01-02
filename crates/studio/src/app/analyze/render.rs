//! Reproducible, bounded captures independent of the physical device.
mod bars;
mod panel;
#[cfg(test)]
mod tests;
use super::*;
use crate::components::status::Message;
use perty_core::{midi::MidiNote, units::Hertz};
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    identity::InstrumentId,
    notes::NoteVelocity,
    sampling::UnitValue,
};
use perty_render::owned_patch::jobs::{
    ArrangementNote, ArrangementNoteRequest, audition::LiveControls, needs_arrangement,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Request {
    instrument: InstrumentId,
    key: MidiNote,
    velocity: NoteVelocity,
    hold: FrameCount,
    tail: FrameCount,
    rate: DeviceSampleRate,
}

#[derive(Clone, Copy)]
pub(super) struct Receipt {
    pub(super) request: Request,
    pub(super) revision: ProjectRevision,
    pub(super) release: FrameCount,
    path: Path,
    mapped: MidiNote,
    hz: Hertz,
}

/// What the note passes on its way to the capture.
#[derive(Clone, Copy)]
enum Path {
    Instrument,
    /// Mod Grids can reach other tracks and the mix, so they need the whole arrangement.
    Arrangement,
}

impl Path {
    const fn describe(self) -> &'static str {
        match self {
            Self::Instrument => "instrument audition without track mix",
            Self::Arrangement => {
                "arrangement with its Mod Grids and mix, without other notes and automation"
            }
        }
    }
}

impl Request {
    fn parse(
        instrument: InstrumentId,
        key: &str,
        velocity: &str,
        hold: &str,
        tail: &str,
        rate: DeviceSampleRate,
    ) -> Result<Self, Error> {
        let velocity = velocity.parse::<u8>()?;
        if !(1..=127).contains(&velocity) {
            return Err("Velocity must be 1–127".into());
        }
        let duration = |s: &str, low: u32| -> Result<FrameCount, Error> {
            let ms = s.parse::<u32>()?;
            if !(low..=10000).contains(&ms) {
                return Err(format!("Duration must be {low}–10000 ms").into());
            }
            Ok(FrameCount::new(
                (u64::from(ms) * u64::from(rate.as_u32()) + 500) / 1000,
            ))
        };
        Ok(Self {
            instrument,
            key: MidiNote::new(key.parse()?)?,
            velocity: NoteVelocity::new(UnitValue::try_from(f32::from(velocity) / 127.)?),
            hold: duration(hold, 1)?,
            tail: duration(tail, 0)?,
            rate,
        })
    }

    fn render(self, snapshot: &ProjectSnapshot, cancel: &AtomicBool) -> Result<Arc<Clip>, Error> {
        let instrument = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == self.instrument)
            .ok_or("Instrument removed")?;
        let (samples, receipt) = if needs_arrangement(snapshot) {
            self.in_arrangement(snapshot, cancel)?
        } else {
            self.alone(snapshot, cancel)?
        };
        if samples.iter().flatten().all(|v| *v == 0.) {
            return Err(match receipt.path {
                Path::Instrument => "Silent render · check patch and gain",
                Path::Arrangement => "Silent render · check patch, gain, mute and solo",
            }
            .into());
        }
        Ok(Arc::new(Clip {
            sample: None,
            song: None,
            loop_range: None,
            sample_revision: None,
            mono: false,
            label: format!(
                "Instrument {} · rev {} · MIDI {} → {} · {:.2} Hz",
                self.instrument.as_u64(),
                snapshot.revision().ordinal().as_u64(),
                self.key.as_u8(),
                receipt.mapped.as_u8(),
                receipt.hz.as_f32()
            ),
            samples,
            rate: self.rate,
            source: Some(SourceId {
                capture: None,
                target: ObservationTarget::InstrumentChannel {
                    channel: instrument.channel.id,
                },
                key: Some(self.key),
            }),
            receipt: Some(receipt),
            state: Phase::Render,
            missed: FrameCount::ZERO,
            truncated: false,
        }))
    }

    fn alone(
        self,
        snapshot: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<(Vec<[f32; 2]>, Receipt), Error> {
        let mut plan = Audition::prepare(
            snapshot,
            self.instrument,
            self.key,
            self.rate,
            LiveControls::Off,
        )?;
        let (mapped, hz) = plan.expected_pitch();
        let quantum = usize::try_from(perty_engine::time::QUANTUM_FRAMES)?;
        let mut block = [[0.; 2]; 256];
        plan.render(block[..quantum].as_flattened_mut())?;
        let hold = self.hold.as_usize().ok_or("Hold too long")?;
        let tail = self.tail.as_usize().ok_or("Tail too long")?;
        let mut samples = Vec::with_capacity(hold + tail);
        // Queue edges at the stream clock. Account for the initial output carry
        // and schedule the release at the first quantum covering the hold.
        plan.sequence_edge(self.key, Some(self.velocity))?;
        while samples.len() < hold {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let count = (hold - samples.len()).min(block.len());
            plan.render(block[..count].as_flattened_mut())?;
            samples.extend_from_slice(&block[..count]);
        }
        plan.sequence_edge(self.key, None)?;
        let mut left = tail.max(quantum * 2);
        while left > 0 {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let count = left.min(block.len());
            plan.render(block[..count].as_flattened_mut())?;
            samples.extend_from_slice(&block[..count.min(hold + tail - samples.len())]);
            left -= count;
        }
        plan.interrupt()?;
        let quantum = u64::from(perty_engine::time::QUANTUM_FRAMES);
        let receipt = Receipt {
            request: self,
            revision: snapshot.revision(),
            release: FrameCount::new(self.hold.as_u64().div_ceil(quantum) * quantum),
            path: Path::Instrument,
            mapped,
            hz,
        };
        Ok((samples, receipt))
    }

    fn in_arrangement(
        self,
        snapshot: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<(Vec<[f32; 2]>, Receipt), Error> {
        let request = ArrangementNoteRequest {
            instrument: self.instrument,
            key: self.key,
            velocity: self.velocity,
            hold: self.hold,
            tail: self.tail,
            rate: self.rate,
        };
        let note = ArrangementNote::render(snapshot, request, || cancel.load(Ordering::Acquire))?
            .ok_or("Cancelled")?;
        let (mapped, hz) = note.expected_pitch();
        let receipt = Receipt {
            request: self,
            revision: snapshot.revision(),
            release: note.release(),
            path: Path::Arrangement,
            mapped,
            hz,
        };
        Ok((note.stereo().to_vec(), receipt))
    }
}

impl Clip {
    fn json(self: &Arc<Self>) -> Result<String, Error> {
        let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(self.rate))?;
        meter.push_interleaved_stereo(self.samples.as_flattened());
        let levels = meter.reading();
        let whole = super::detail::Selection {
            clip: self.clone(),
            channel: Channel::Mid,
            bounds: 0..self.samples.len(),
            against: None,
        };
        let measurements = whole.report(super::measure::STEPS, false)?;
        let note=self.receipt.map(|r|serde_json::json!({
            "instrument":r.request.instrument.as_u64(),"revision":r.revision.to_string(),
            "signal_path":r.path.describe(),"key":r.request.key.as_u8(),"mapped_key":r.mapped.as_u8(),
            "expected_hz":r.hz.as_f32(),"velocity":(r.request.velocity.as_unit().as_normalized().as_f32()*127.).round(),
            "requested_hold_frames":r.request.hold.as_u64(),"release_frame":r.release.as_u64(),"tail_frames":r.request.tail.as_u64()
        }));
        let mut export = serde_json::json!({
            "source":self.label,"sample_rate":self.rate.as_u32(),"frames":self.samples.len(),
            "note":note,"state":format!("{:?}",self.state),"lost_frames":self.missed.as_u64(),"truncated":self.truncated,
            "measurements":measurements
        });
        // Levels say nothing about a control signal.
        if !self.control() {
            export["peak_dbfs"] = serde_json::json!(levels.peak_db);
            export["true_peak_dbtp"] = serde_json::json!(levels.true_peak_db);
            export["clip_count"] = serde_json::json!(levels.clip_count);
        }
        Ok(serde_json::to_string_pretty(&export)?)
    }
    fn save(self: &Arc<Self>, path: &std::path::Path) -> Result<(), Error> {
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .ok_or("Enter a new .wav or .json path")?;
        let wav = ext.eq_ignore_ascii_case("wav");
        if !wav && !ext.eq_ignore_ascii_case("json") {
            return Err("Use .wav or .json".into());
        }
        crate::new_file::write(path, |file| {
            if wav {
                perty_render::owned_patch::jobs::wav::write(
                    file,
                    self.rate,
                    &self.samples,
                    || true,
                )?;
            } else {
                std::io::Write::write_all(file, self.json()?.as_bytes())?;
            }
            Ok(())
        })
    }
    pub(super) fn excerpt(self: &Arc<Self>, start: &str, end: &str) -> Result<Excerpt, Error> {
        let frames = |ms: &str| -> Result<usize, Error> {
            Ok(usize::try_from(
                u64::from(ms.parse::<u32>()?) * u64::from(self.rate.as_u32()) / 1000,
            )?)
        };
        let start = frames(start)?;
        let end = if end.is_empty() {
            self.samples.len()
        } else {
            frames(end)?
        };
        if start >= end || end > self.samples.len() {
            return Err("Select a nonempty interval inside this capture".into());
        }
        Ok(Excerpt {
            clip: self.clone(),
            bounds: start..end,
            subtract: None,
            repeat: false,
        })
    }
}

pub(in crate::app) struct Excerpt {
    pub(super) clip: Arc<Clip>,
    pub(super) bounds: std::ops::Range<usize>,
    pub(super) subtract: Option<Arc<Clip>>,
    pub(super) repeat: bool,
}
impl Excerpt {
    pub(in crate::app) fn playback(
        &self,
        rate: DeviceSampleRate,
    ) -> impl Iterator<Item = [f32; 2]> + '_ {
        let mut phase = 0u64;
        let src = u64::from(self.clip.rate.as_u32());
        let dst = u64::from(rate.as_u32());
        let frame_at = |index: usize| {
            let at = self.bounds.start.checked_add(index)?;
            if at >= self.bounds.end {
                return None;
            }
            let b = *self.clip.samples.get(at)?;
            Some(match &self.subtract {
                Some(a) => residual(b, *a.samples.get(at)?),
                None => b,
            })
        };
        std::iter::from_fn(move || {
            let period = u64::try_from(self.bounds.len()).ok()?.checked_mul(dst)?;
            if self.repeat && period > 0 {
                phase %= period;
            }
            let center = usize::try_from(phase / dst).ok()?;
            let frame = frame_at(center)?;
            let remainder = phase % dst;
            phase = phase.checked_add(src)?;
            if src == dst {
                return Some(frame.map(|x| x.clamp(-1., 1.)));
            }
            // Hann-windowed sinc, band-limited to the lower Nyquist frequency.
            // Normalize at the excerpt boundaries without reading outside them.
            let fraction = u32::try_from(remainder).ok()? as f32 / rate.as_f32();
            let cutoff = (rate.as_f32() / self.clip.rate.as_f32()).min(1.);
            let mut sum = [0.; 2];
            let mut weight = 0.;
            for offset in -31i16..=32 {
                let Some(pair) = center
                    .checked_add_signed(isize::from(offset))
                    .and_then(frame_at)
                else {
                    continue;
                };
                let x = (f32::from(offset) - fraction) * std::f32::consts::PI;
                let sinc = if x == 0. {
                    cutoff
                } else {
                    (x * cutoff).sin() / x
                };
                let w = sinc * (1. + (x / 32.).cos());
                weight += w;
                sum[0] += pair[0] * w;
                sum[1] += pair[1] * w;
            }
            Some(sum.map(|x| (x / weight).clamp(-1., 1.)))
        })
    }
}

enum Job {
    Sample(
        ProjectSnapshot,
        crate::app::samples::AnalysisSource,
        Arc<AtomicBool>,
    ),
    Note(ProjectSnapshot, Request, Arc<AtomicBool>),
    Bars(ProjectSnapshot, Box<bars::Bars>, Arc<AtomicBool>),
    Export(Arc<Clip>, std::path::PathBuf),
}
enum Done {
    Note(Arc<AtomicBool>, Result<Arc<Clip>, String>),
    Export(Message),
}
#[derive(Clone, Default)]
pub(super) struct Cancellation(std::rc::Rc<std::cell::RefCell<Option<Arc<AtomicBool>>>>);
impl Cancellation {
    fn replace(&self, token: Arc<AtomicBool>) {
        self.cancel();
        self.0.replace(Some(token));
    }
    pub(super) fn cancel(&self) {
        if let Some(token) = self.0.take() {
            token.store(true, Ordering::Release);
        }
    }
}

pub(super) struct Jobs {
    tx: SyncSender<Job>,
    pub(super) cancellation: Cancellation,
    _delivery: Mailbox<Done>,
}
impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}
impl Jobs {
    pub(super) fn new(
        ui: &Runtime,
        actions: SyncSender<Action>,
        notice: crate::console::EditorStatus,
    ) -> Result<Self, RuntimeError> {
        let delivery = ui.mailbox(Capacity::new(4)?, move |_, result| match result {
            Done::Note(token, result) => {
                if token.load(Ordering::Acquire) {
                    return Ok(());
                }
                match result {
                    Ok(clip) => {
                        let label = clip.label.clone();
                        notice.set(match actions.try_send(Action::Load(clip, token)) {
                            Ok(()) => Message::info(format!("Rendered · {label}")),
                            Err(_) => Message::error("Cannot display result · analysis busy"),
                        })
                    }
                    Err(e) => notice.set(Message::error(e)),
                }
            }
            Done::Export(text) => notice.set(text),
        })?;
        let (tx, rx) = mpsc::sync_channel(2);
        let responses = delivery.sender();
        std::thread::Builder::new()
            .name("studio-capture".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let mut result = match job {
                        Job::Sample(snapshot, source, token) => {
                            if token.load(Ordering::Acquire) {
                                continue;
                            }
                            let result = source
                                .capture(&snapshot, &token)
                                .map(|data| {
                                    Arc::new(Clip {
                                        sample: Some(source),
                                        song: None,
                                        loop_range: data.loop_range,
                                        sample_revision: Some(snapshot.revision()),
                                        mono: data.mono,
                                        receipt: None,
                                        label: format!(
                                            "{} · rev {}",
                                            data.label,
                                            snapshot.revision().ordinal().as_u64()
                                        ),
                                        rate: data.rate,
                                        samples: data.frames,
                                        state: Phase::Render,
                                        source: None,
                                        missed: FrameCount::ZERO,
                                        truncated: data.truncated,
                                    })
                                })
                                .map_err(|e| e.to_string());
                            Done::Note(token, result)
                        }
                        Job::Note(snapshot, request, token) => {
                            if token.load(Ordering::Acquire) {
                                continue;
                            }
                            let result =
                                request.render(&snapshot, &token).map_err(|e| e.to_string());
                            Done::Note(token, result)
                        }
                        Job::Bars(snapshot, bars, token) => {
                            if token.load(Ordering::Acquire) {
                                continue;
                            }
                            let result = bars.render(&snapshot, &token).map_err(|e| e.to_string());
                            Done::Note(token, result)
                        }
                        Job::Export(clip, path) => Done::Export(match clip.save(&path) {
                            Ok(()) => {
                                Message::info(format!("Saved {} · {}", clip.label, path.display()))
                            }
                            Err(e) => Message::error(format!("Export failed · {e}")),
                        }),
                    };
                    loop {
                        match responses.send(result) {
                            Ok(()) => break,
                            Err(SendError::Closed(_)) => return,
                            Err(SendError::Full(item)) => {
                                result = item;
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                    }
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        Ok(Self {
            tx,
            cancellation: Cancellation::default(),
            _delivery: delivery,
        })
    }
}

impl Editor {
    pub(in crate::app) fn sample(
        &self,
        snapshot: ProjectSnapshot,
        source: crate::app::samples::AnalysisSource,
    ) -> Result<bool, RuntimeError> {
        let token = Arc::new(AtomicBool::new(false));
        if self
            .jobs
            .tx
            .try_send(Job::Sample(snapshot, source, token.clone()))
            .is_err()
        {
            return Ok(false);
        }
        self.jobs.cancellation.replace(token);
        self.message.set(Message::info("Reading sample…"))?;
        Ok(true)
    }
}
