//! Cold inspection of immutable intervals. A single pending selection replaces older work.
mod balance;
pub(super) mod metrics;
mod tabs;
mod timeline;
use super::*;
use std::ops::Range;

#[derive(Clone)]
pub(super) struct Selection {
    pub(super) clip: Arc<Clip>,
    pub(super) channel: Channel,
    /// The pinned capture A.
    pub(super) against: Option<Arc<Selection>>,
    pub(super) bounds: Range<usize>,
}
impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.clip, &other.clip)
            && self.channel == other.channel
            && self.bounds == other.bounds
            && self.against == other.against
    }
}
impl Selection {
    pub(super) fn reference(settings: &Settings) -> Option<Arc<Self>> {
        let clip = settings.reference.clone()?;
        Some(Arc::new(Self {
            channel: settings.pinned_channel,
            bounds: settings
                .pinned_range
                .clone()
                .unwrap_or(0..clip.samples.len()),
            clip,
            against: None,
        }))
    }
    pub(super) fn new(clip: &Arc<Clip>, settings: &Settings) -> Option<Self> {
        if settings.frozen.is_none() && matches!(clip.state, Phase::Live | Phase::Release) {
            return None;
        }
        Some(Self {
            clip: clip.clone(),
            channel: clip.channel(settings.channel),
            against: Self::reference(settings),
            bounds: settings.range.clone().unwrap_or(0..clip.samples.len()),
        })
    }
}
#[derive(Clone, Default)]
struct Report(Option<Arc<Result<Details, String>>>);
impl PartialEq for Report {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}
pub(super) struct Inspector {
    report: Signal<Report>,
    _delivery: Mailbox<(Selection, Report)>,
}
type Request = Box<dyn FnMut(&Frame) -> Result<(), RuntimeError>>;
impl Inspector {
    pub(super) fn new(ui: &Runtime) -> Result<(Self, Request), RuntimeError> {
        let report = ui.signal(Report::default());
        let shown = report.clone();
        let wanted = std::rc::Rc::new(std::cell::RefCell::new(None));
        let current = wanted.clone();
        let delivery = ui.mailbox(Capacity::new(2)?, move |_, (key, result)| {
            if current.borrow().as_ref() == Some(&key) {
                shown.set(result)?;
            }
            Ok(())
        })?;
        let (wake, rx) = mpsc::sync_channel(1);
        let pending = Arc::new(Mutex::new(None::<Selection>));
        let slot = pending.clone();
        let target = delivery.sender();
        std::thread::Builder::new()
            .name("studio-inspector".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let Some(next) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                        continue;
                    };
                    let result = next.inspect().map_err(|e| e.to_string());
                    let mut item = (next, Report(Some(Arc::new(result))));
                    loop {
                        match target.send(item) {
                            Ok(()) => break,
                            Err(SendError::Closed(_)) => return,
                            Err(SendError::Full(value)) => {
                                item = value;
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                    }
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        let clear = report.clone();
        let request = move |frame: &Frame| {
            let next = frame.0.inspection.clone();
            if *wanted.borrow() != next {
                clear.set(Report::default())?;
                wanted.replace(next.clone());
                *pending.lock().unwrap_or_else(|e| e.into_inner()) = next;
                if let Err(TrySendError::Disconnected(())) = wake.try_send(()) {
                    clear.set(Report(Some(Arc::new(Err("Inspector stopped".into())))))?;
                }
            }
            Ok(())
        };
        Ok((
            Self {
                report,
                _delivery: delivery,
            },
            Box::new(request),
        ))
    }
}
struct Details {
    timeline: Arc<timeline::Audio>,
    wave: VizScene,
    waveform: (Arc<WaveformMipmap>, WaveformViewSpec),
    waterfall: VizScene,
    stereo: VizScene,
    levels: VizScene,
    spectrum: VizScene,
    envelope: Vec<(f64, f64)>,
    /// The envelope of A, where it can be compared.
    reference: Vec<(f64, f64)>,
    balance: balance::Balance,
    /// Bar numbers and where they start.
    bars: Vec<(u32, f64)>,
    interval: (f64, f64),
    release: Option<f64>,
    pitch: String,
    bands: String,
    readings: readings::Readings,
    difference: Option<readings::Difference>,
    mono: bool,
}

#[cfg(test)]
mod tests;
