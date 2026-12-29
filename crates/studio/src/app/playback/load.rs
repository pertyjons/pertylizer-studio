//! How long blocks take to render, compared with how long they play.
use super::*;
use std::{
    sync::atomic::{AtomicU32, AtomicU64, fence},
    time::Duration,
};

/// Each step holds the blocks that took up to this many percent of their duration more.
const STEP: u64 = 5;
/// The last step also holds every slower block.
const STEPS: usize = 41;

/// Counted by the thread that renders and read by the UI while it plays. The
/// device callback never touches it.
pub(super) struct Load {
    /// Odd while a block is being counted, so that a reader never mixes two blocks.
    turn: AtomicU64,
    period: AtomicU64,
    blocks: AtomicU64,
    total: AtomicU64,
    last: AtomicU64,
    longest: AtomicU64,
    longest_at: AtomicU64,
    late: AtomicU64,
    steps: [AtomicU32; STEPS],
}

impl Default for Load {
    fn default() -> Self {
        Self {
            turn: AtomicU64::default(),
            period: AtomicU64::default(),
            blocks: AtomicU64::default(),
            total: AtomicU64::default(),
            last: AtomicU64::default(),
            longest: AtomicU64::default(),
            longest_at: AtomicU64::default(),
            late: AtomicU64::default(),
            steps: std::array::from_fn(|_| AtomicU32::default()),
        }
    }
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl Load {
    /// Counts one block. Only the thread that renders may call this.
    pub(super) fn record(&self, elapsed: Duration, period: Duration) {
        let (elapsed, period) = (nanos(elapsed), nanos(period).max(1));
        let block = self.blocks.load(Ordering::Relaxed);
        let turn = self.turn.load(Ordering::Relaxed);
        self.turn.store(turn + 1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.period.store(period, Ordering::Relaxed);
        self.last.store(elapsed, Ordering::Relaxed);
        self.total.fetch_add(elapsed, Ordering::Relaxed);
        if elapsed > self.longest.load(Ordering::Relaxed) {
            self.longest.store(elapsed, Ordering::Relaxed);
            self.longest_at.store(block, Ordering::Relaxed);
        }
        if elapsed > period {
            self.late.fetch_add(1, Ordering::Relaxed);
        }
        let step = elapsed.saturating_mul(100 / STEP).div_ceil(period);
        let step = usize::try_from(step.saturating_sub(1)).unwrap_or(STEPS);
        let step = step.min(STEPS - 1);
        self.steps[step].fetch_add(1, Ordering::Relaxed);
        self.blocks.store(block + 1, Ordering::Relaxed);
        self.turn.store(turn + 2, Ordering::Release);
    }

    /// None before the first block. `missing` is what the device has lacked so far.
    pub(super) fn read(&self, missing: FrameCount) -> Option<LoadReading> {
        loop {
            let turn = self.turn.load(Ordering::Acquire);
            if turn.is_multiple_of(2) {
                let reading = self.values(missing);
                fence(Ordering::Acquire);
                if self.turn.load(Ordering::Relaxed) == turn {
                    return reading;
                }
            }
            // Counting a block takes far less time than rendering the next one.
            std::thread::yield_now();
        }
    }

    fn values(&self, missing: FrameCount) -> Option<LoadReading> {
        let blocks = self.blocks.load(Ordering::Relaxed);
        if blocks == 0 {
            return None;
        }
        let time = |value: &AtomicU64| Duration::from_nanos(value.load(Ordering::Relaxed));
        let period = time(&self.period);
        // The slowest block that is not among the slowest hundredth.
        let mut left = blocks / 100 + 1;
        let mut slow = None;
        for (at, step) in self.steps.iter().enumerate().rev() {
            let count = u64::from(step.load(Ordering::Relaxed));
            if count >= left {
                slow = (at < STEPS - 1).then_some((at as u64 + 1) * STEP);
                break;
            }
            left -= count;
        }
        Some(LoadReading {
            period,
            blocks,
            last: time(&self.last),
            mean: Duration::from_nanos(self.total.load(Ordering::Relaxed) / blocks),
            longest: time(&self.longest),
            longest_at: period.mul_f64(self.longest_at.load(Ordering::Relaxed) as f64),
            late: self.late.load(Ordering::Relaxed),
            most: slow,
            missing,
        })
    }
}

/// The render times since playback started.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoadReading {
    /// How long one block plays, which is the time there is to render it.
    pub(crate) period: Duration,
    pub(crate) blocks: u64,
    #[cfg_attr(
        not(any(test, target_os = "linux")),
        expect(dead_code, reason = "only automation reads it")
    )]
    pub(crate) last: Duration,
    pub(crate) mean: Duration,
    pub(crate) longest: Duration,
    /// When the slowest block came, in rendered time from the start.
    pub(crate) longest_at: Duration,
    /// Blocks that took longer to render than to play.
    pub(crate) late: u64,
    /// 99 of 100 blocks took at most this many percent. None above 200.
    pub(crate) most: Option<u64>,
    pub(crate) missing: FrameCount,
}

impl LoadReading {
    pub(crate) fn percent(&self, time: Duration) -> f64 {
        100. * time.as_secs_f64() / self.period.as_secs_f64().max(f64::MIN_POSITIVE)
    }

    /// Lines for the Playback tool. Without a device nothing can be missing.
    pub(super) fn text(&self, device: bool) -> String {
        let time = |time: Duration| {
            format!(
                "{:.2} ms ({:.0}%)",
                time.as_secs_f64() * 1000.,
                self.percent(time)
            )
        };
        format!(
            "Block {:.2} ms · {} rendered\nMean {}\nLongest {} at {:.1} s\n99 of 100 {}\nToo slow {} blocks\n{}",
            self.period.as_secs_f64() * 1000.,
            self.blocks,
            time(self.mean),
            time(self.longest),
            self.longest_at.as_secs_f64(),
            self.most
                .map_or_else(|| "above 200%".into(), |most| format!("at most {most}%")),
            self.late,
            if device {
                format!("Missing {} frames", self.missing.as_u64())
            } else {
                "No audio output".into()
            }
        )
    }
}

#[cfg(target_os = "linux")]
/// The latest playback that was rendered, also after it has ended.
#[derive(Clone, Debug)]
pub(crate) struct PlaybackReading {
    pub(crate) source: String,
    pub(crate) playing: bool,
    pub(crate) device: bool,
    /// None until the first block is rendered.
    pub(crate) load: Option<LoadReading>,
}

impl Press {
    /// Asks the device itself, which can lack frames after the last block is rendered.
    fn reading(&self) -> Option<LoadReading> {
        self.load.read(self.missed())
    }
}

impl State {
    pub(super) fn show_load(&self, press: &Press) -> Result<(), RuntimeError> {
        match press.reading() {
            Some(load) => self.load.set(format!(
                "{}\n{}",
                press.source.label(),
                load.text(press.output.is_some())
            )),
            None => Ok(()),
        }
    }
}

impl Controller {
    pub(in crate::app) fn load(&self) -> ReadSignal<String> {
        self.state.load.read_only()
    }

    #[cfg(target_os = "linux")]
    pub(in crate::app) fn playback(&self) -> Option<PlaybackReading> {
        let latest = self.state.latest.borrow();
        let press = latest.as_ref()?;
        let current = self.state.current.borrow();
        Some(PlaybackReading {
            source: press.source.label(),
            playing: current.as_ref().is_some_and(|c| Arc::ptr_eq(c, press)),
            device: press.output.is_some(),
            load: press.reading(),
        })
    }
}

#[cfg(test)]
mod tests;
