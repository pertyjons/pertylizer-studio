//! Cold unison layout. Each producer uses only its instrument grant.
use super::{ExecutionScope, GraphIr};
use crate::quantities::{Gain, NormalizedValue, PitchCents, Ratio};

#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct UnisonSettings {
    detune: PitchCents,
    spread: NormalizedValue,
}
impl UnisonSettings {
    pub const fn new(detune: PitchCents, spread: NormalizedValue) -> Self {
        Self { detune, spread }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UnisonLane {
    pub(crate) first: u16,
    pub(crate) last: u16,
    pub(crate) pitch_ratio: Ratio,
    pub(crate) pan: [Gain; 2],
}
impl GraphIr {
    pub(crate) fn validate_unison(&self) -> Result<(), crate::diagnostics::CompileError> {
        for entry in self.tunings() {
            if !entry.scope.is_voice() && entry.allocation != super::VoiceAllocation::Polyphonic {
                return Err(crate::diagnostics::CompileError::AllocationScope {
                    scope: entry.scope,
                });
            }
            let super::VoiceAllocation::Unison(settings) = entry.allocation else {
                continue;
            };
            if self.stack_width(entry.scope) <= 1 {
                continue;
            }
            let outer = settings.detune.as_f32().abs() / 2400.0;
            let high = outer.exp2();
            let low = (-outer).exp2();
            for key in 0..=127 {
                let key = crate::quantities::MidiNote::new(key).map_err(|_| {
                    crate::diagnostics::CompileError::UnisonPitch { scope: entry.scope }
                })?;
                let hz = entry.tuning.frequency_of(key).as_f32();
                if !(hz * high).is_finite() || hz * low <= 0.0 {
                    return Err(crate::diagnostics::CompileError::UnisonPitch {
                        scope: entry.scope,
                    });
                }
            }
        }
        Ok(())
    }

    pub fn scope_unison(&self, scope: ExecutionScope) -> Option<UnisonSettings> {
        if !scope.is_voice() {
            return None;
        }
        match self.scope_allocation(scope) {
            super::VoiceAllocation::Unison(settings) => Some(settings),
            _ => None,
        }
    }
    pub fn scope_allocation(&self, scope: ExecutionScope) -> super::VoiceAllocation {
        self.tunings()
            .iter()
            .find(|t| t.scope() == scope)
            .map(|t| t.allocation)
            .unwrap_or_default()
    }

    pub(crate) fn stack_width(&self, scope: ExecutionScope) -> u32 {
        if self.scope_unison(scope).is_none() {
            return 1;
        }
        let d = self.declarations();
        if let ExecutionScope::InstrumentVoice(instrument) = scope {
            return d
                .voice_group_grants
                .iter()
                .filter(|g| g.instrument() == instrument)
                .map(|g| g.notes().get())
                .max()
                .unwrap_or(1);
        }
        d.note_producers
            .iter()
            .map(|p| p.simultaneous_notes.get())
            .max()
            .unwrap_or(1)
    }

    pub(crate) fn unison_lane(&self, scope: ExecutionScope, instance: usize) -> Option<UnisonLane> {
        let settings = self.scope_unison(scope)?;
        let index = u32::try_from(instance).ok()?;
        let declarations = self.declarations();
        let mut start = 0_u32;
        for (producer, group) in declarations.note_producers.iter().enumerate() {
            let end = start.checked_add(group.simultaneous_notes.get())?;
            if index < end {
                let (first, count) = if let ExecutionScope::InstrumentVoice(instrument) = scope {
                    // GroupPolicy lays each producer's grants out in instrument identity order.
                    let mut first = start;
                    let mut count = 0;
                    for grant in &declarations.voice_group_grants {
                        if usize::from(grant.producer().as_u16()) != producer {
                            continue;
                        }
                        if grant.instrument() < instrument {
                            first = first.checked_add(grant.notes().get())?;
                        }
                        if grant.instrument() == instrument {
                            count = grant.notes().get();
                        }
                    }
                    (first, count)
                } else {
                    (start, group.simultaneous_notes.get())
                };
                let last = first.checked_add(count.checked_sub(1)?)?;
                if index < first || index > last {
                    return None;
                }
                let position = if count > 1 {
                    f32::from(u16::try_from(index - first).ok()?)
                        / f32::from(u16::try_from(count - 1).ok()?)
                        * 2.0
                        - 1.0
                } else {
                    0.0
                };
                let spread = settings.spread.as_f32();
                let pan = if count == 1 || spread == 0.0 {
                    [1.0; 2]
                } else {
                    let angle = (1.0 + position * spread) * std::f32::consts::FRAC_PI_4;
                    [
                        1.0 + spread * (angle.cos() - 1.0),
                        1.0 + spread * (angle.sin() - 1.0),
                    ]
                };
                return Some(UnisonLane {
                    first: u16::try_from(first).ok()?,
                    last: u16::try_from(last).ok()?,
                    pitch_ratio: Ratio::new((settings.detune.as_f32() * position / 2400.0).exp2())
                        .ok()?,
                    pan: [Gain::new(pan[0]).ok()?, Gain::new(pan[1]).ok()?],
                });
            }
            start = end;
        }
        None
    }
}
