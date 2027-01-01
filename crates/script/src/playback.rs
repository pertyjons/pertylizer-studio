//! What playback refuses in a control or audio Script that compiles.
//!
//! The renderer and Studio's editor share these rules. A Script that breaks one
//! stays in the project and does not play.
use crate::{Diagnostic, ast::OutChannel, parse};

/// How many values a program's `out` statements can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OutputSlots(u8);

impl OutputSlots {
    /// `out` or `out1`.
    pub const ONE: Self = Self(1);
    /// `out.left` and `out.right`.
    pub const STEREO: Self = Self(2);
    /// `out1` to `out4`.
    pub const FOUR: Self = Self(4);

    const fn holds(self, slot: u8) -> bool {
        slot < self.0
    }
}

/// Every output statement past the ones that playback reads.
#[must_use]
pub fn refused_outputs(source: &str, slots: OutputSlots) -> Vec<Diagnostic> {
    let (program, _) = parse(source);
    program
        .outputs
        .iter()
        .filter_map(|output| {
            let (slot, name) = match output.channel {
                OutChannel::Mono | OutChannel::Left | OutChannel::Pitch => (0, "out"),
                OutChannel::Right => (1, "out.right"),
                OutChannel::Vel => (1, "out.vel"),
                OutChannel::Dur => (2, "out.dur"),
                OutChannel::Gate => (3, "out.gate"),
                OutChannel::Out(slot) => (
                    slot,
                    ["out1", "out2", "out3", "out4"]
                        .get(usize::from(slot))
                        .copied()
                        .unwrap_or("out"),
                ),
            };
            (!slots.holds(slot)).then(|| {
                Diagnostic::error(
                    output.span,
                    format!("playback does not read `{name}` from this Script"),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
