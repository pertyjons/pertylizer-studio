//! Compiled admission over anchor phases.
//!
//! [`AdmittedCompiledStream`](crate::schedule::AdmittedCompiledStream) is built on this scan,
//! and preparation accepts that type, so the proof travels with the stream.
//!
//! ADR-0046 clause 4. A compiled plan is admitted against the compiled share, and the check
//! is not "how many events land in each absolute quantum" — that is the wrong question,
//! because which quantum a frame belongs to depends on where the stream was anchored.
//!
//! Two events at frames 63 and 64 sit in different quanta from an anchor at zero and in the
//! same quantum from an anchor one frame later. A plan admitted on the first reading would
//! fault at publication after an ordinary seek. The clause says so directly: admission
//! "rejects the plan if any window of `Q` consecutive integer frame positions contains more
//! events than the share", and "that sliding-window test is exactly the worst case over all
//! `Q` integer anchor phases".

use thiserror::Error;

use crate::quantities::EventCount;
use crate::time::{PlanPosition, QUANTUM_FRAMES};

/// Why a compiled stream was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AdmissionError {
    /// Some `Q`-frame window holds more compiled events than the share admits.
    #[error(
        "a {quantum}-frame window at {window_start} holds {requested} compiled events against a \
         share of {share}"
    )]
    WindowOverShare {
        /// First frame of the densest window found.
        window_start: PlanPosition,
        /// How many events it holds.
        requested: EventCount,
        /// The compiled share.
        share: EventCount,
        /// `Q`, in frames.
        quantum: u32,
    },
}

/// The **first** `Q`-frame window over `share`, and where it starts.
///
/// Only windows that *begin at an event* need checking to decide **whether** a stream is
/// admissible: sliding a window forward without passing an event cannot add one, so every
/// window's count equals that of the last window aligned to an event at or before it. That
/// is why `Q` anchor phases collapse to one pass.
///
/// **Which window is named is a different question**, and an event-aligned answer is the
/// wrong one. `HOST-INV-021` asks the refusal to name "the exact first over-full half-open
/// `Q`-frame window", and the first such window rarely begins at an event: with `Q` = 64,
/// a share of one and events at 63 and 64, every window from `[1, 65)` to `[63, 127)`
/// holds both, so the first begins at frame **1**. Naming 63 names a real over-full window
/// and not the earliest one — that is, not the anchor phase at which the stream first
/// fails.
///
/// So the scan finds the earliest event-aligned overrun and then walks its start back to
/// the earliest window holding the same overrun. Let `e_i` be the first event whose window
/// is over-full; the window must hold `share + 1` events, so it must reach `e_(i+share)`,
/// and the earliest start that does is `e_(i+share) - Q + 1`. Nothing earlier can be
/// over-full: any over-full window holds `share + 1` consecutive events `e_k..e_(k+share)`
/// with `k >= i`, and its start is therefore at least that same bound.
///
/// No event before `e_i` falls in that window either — if one did, the window aligned to
/// *it* would hold `share + 1` events and would have been found first — so the count is
/// taken from `e_i` forward.
fn first_window_over<T: Copy>(
    sorted: &[T],
    share: EventCount,
    frame: impl Fn(T) -> u64 + Copy,
) -> Option<(u64, usize)> {
    let quantum = u64::from(QUANTUM_FRAMES);
    let mut end = 0_usize;
    for (start, first) in sorted.iter().copied().map(frame).enumerate() {
        if end < start {
            end = start;
        }
        while end < sorted.len() && frame(sorted[end]).saturating_sub(first) < quantum {
            end += 1;
        }
        let count = end - start;
        if u32::try_from(count).unwrap_or(u32::MAX) <= share.get() {
            continue;
        }
        // The `share + 1`-th event in this window: the one whose presence makes it
        // over-full, and the one the earliest window has to reach.
        let Some(decisive) = share
            .as_usize()
            .and_then(|share| start.checked_add(share))
            .and_then(|index| sorted.get(index))
            .copied()
            .map(frame)
        else {
            // `count > share` means the index exists; a platform that cannot name it is
            // reported at the event-aligned start rather than answered with a guess.
            return Some((first, count));
        };
        let window_start = decisive.saturating_sub(quantum - 1);
        let mut held = 0_usize;
        for position in &sorted[start..] {
            if frame(*position).saturating_sub(window_start) >= quantum {
                break;
            }
            held += 1;
        }
        return Some((window_start, held));
    }
    None
}

/// Admit a linear compiled stream against its share.
///
/// `positions` must be sorted; a compiled schedule already is, and sorting here would hide
/// a caller that lost that ordering.
pub fn admit_linear(positions: &[PlanPosition], share: EventCount) -> Result<(), AdmissionError> {
    check_window(positions, share, PlanPosition::as_u64)
}

fn check_window<T: Copy>(
    frames: &[T],
    share: EventCount,
    frame: impl Fn(T) -> u64 + Copy,
) -> Result<(), AdmissionError> {
    let Some((window_start, count)) = first_window_over(frames, share, frame) else {
        return Ok(());
    };
    Err(AdmissionError::WindowOverShare {
        window_start: PlanPosition::new(window_start),
        requested: EventCount::measured(u32::try_from(count).unwrap_or(u32::MAX)),
        share,
        quantum: QUANTUM_FRAMES,
    })
}

#[cfg(test)]
mod tests;
