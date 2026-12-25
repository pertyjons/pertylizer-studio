//! Frozen from 986c83a8; ledger import and error-wrapper adapters only.
//! Finite off-thread Arpeggiator execution over actual incoming records.

use super::Ledger;
use std::num::NonZeroU32;

use perty_core::MidiNote;
use thiserror::Error;

use crate::{
    document::ProjectDocument,
    identity::NodeId,
    note_clock::{PreparedProjectNoteClock, ProjectClockPoint, original::ClockSamples},
    note_generation::GeneratorWindow,
    note_grid::{ArpMilliHertz, ArpMode, ArpRate, ArpVelocity, Arpeggiator},
    note_placement_clock::{NoteClockBinding, PlacementNoteClockError},
    note_random::{ArpRandomKey, NoteRandomContext},
    note_sources::{NoteSourceRecord, gated_gap},
    note_transforms::{ExecutionError, NoteMaterialCount, NoteTransformError},
    notes::{NoteVelocity, TickSpan},
    occurrence::{EmissionOrdinal, EmissionRole, EmissionStep, LocalNoteTick, NoteHost},
    sampling::UnitValue,
};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ArpeggiatorError {
    #[error("arpeggiator clock failed: {0}")]
    Clock(#[from] PlacementNoteClockError),
    #[error("arpeggiator timing is not numerically representable")]
    Precision,
    #[error("more than one physical pulse occupies tick {at:?}")]
    Collision { at: LocalNoteTick },
    #[error("physical pulse index exceeds the exact binary64 domain")]
    IndexDomain,
    #[error("arpeggiator tick arithmetic is not representable")]
    Arithmetic,
}

#[derive(Clone, Copy)]
#[must_use]
struct StepIndex(i128);
#[derive(Clone, Copy)]
struct Step {
    index: StepIndex,
    duration: TickSpan,
}

struct StepSelection {
    anchor: LocalNoteTick,
    phase: LocalNoteTick,
    at: LocalNoteTick,
    step: Step,
}
struct Voice {
    at: LocalNoteTick,
    duration: TickSpan,
    position: u32,
    cycle: u32,
    interval: i16,
    ordinal: EmissionOrdinal,
}

pub(crate) struct ArpProcessor<'a> {
    pub document: &'a ProjectDocument,
    pub host: NoteHost,
    pub node: NodeId,
    pub binding: NoteClockBinding,
    pub clock: Option<&'a PreparedProjectNoteClock>,
    pub random: NoteRandomContext,
}

impl ArpProcessor<'_> {
    fn error(&self, cause: impl Into<ArpeggiatorError>) -> ExecutionError {
        ExecutionError::Arpeggiator {
            node: self.node,
            cause: match cause.into() {
                ArpeggiatorError::Clock(e) => crate::note_arpeggiator::ArpeggiatorError::Clock(e),
                ArpeggiatorError::Precision => crate::note_arpeggiator::ArpeggiatorError::Precision,
                ArpeggiatorError::Collision { at } => {
                    crate::note_arpeggiator::ArpeggiatorError::Collision { at }
                }
                ArpeggiatorError::IndexDomain => {
                    crate::note_arpeggiator::ArpeggiatorError::IndexDomain
                }
                ArpeggiatorError::Arithmetic => {
                    crate::note_arpeggiator::ArpeggiatorError::Arithmetic
                }
            },
        }
    }
    fn arithmetic(&self) -> ExecutionError {
        self.error(ArpeggiatorError::Arithmetic)
    }
    pub(crate) fn render(
        &self,
        arp: &Arpeggiator,
        notes: &[NoteSourceRecord],
        window: GeneratorWindow,
        ledger: &mut Ledger<'_>,
    ) -> Result<Vec<NoteSourceRecord>, ExecutionError> {
        let mut out = Vec::new();
        let mut held = Vec::with_capacity(16);
        let mut clock_queries = ClockSamples::default();
        let mut tick = window.start().get();
        while tick < window.end().get() {
            ledger.charge(Some(self.node))?;
            held.clear();
            self.held_at(notes, LocalNoteTick::new(tick), &mut held, ledger)?;
            if held.is_empty() && arp.latch {
                let mut last_end = None;
                for source in notes {
                    ledger.charge(Some(self.node))?;
                    if let Some(duration) = source.duration().filter(|d| d.as_u64() > 0) {
                        let end = source
                            .onset()
                            .get()
                            .checked_add(i128::from(duration.as_u64()))
                            .ok_or_else(|| self.arithmetic())?;
                        if end <= tick {
                            last_end = Some(last_end.map_or(end, |old: i128| old.max(end)));
                        }
                    }
                }
                if let Some(source_tick) = last_end.and_then(|end| end.checked_sub(1)) {
                    self.held_at(notes, LocalNoteTick::new(source_tick), &mut held, ledger)?;
                }
            }
            if let Some(anchor) = held.iter().map(|source| source.onset()).min() {
                let phase = if arp.continuous_phase {
                    LocalNoteTick::new(0)
                } else {
                    anchor
                };
                if arp.continuous_phase || tick >= phase.get() {
                    let step = match arp.rate {
                        ArpRate::MilliHertz(rate) => self.physical_step(
                            arp,
                            phase,
                            LocalNoteTick::new(tick),
                            rate,
                            ledger,
                            &mut clock_queries,
                        )?,
                        _ => self.integer_step(arp, phase, LocalNoteTick::new(tick))?,
                    };
                    if let Some(step) = step {
                        self.emit_step(
                            arp,
                            &mut held,
                            StepSelection {
                                anchor,
                                phase,
                                at: LocalNoteTick::new(tick),
                                step,
                            },
                            &mut out,
                            ledger,
                        )?;
                    }
                }
            }
            tick = tick.checked_add(1).ok_or_else(|| self.arithmetic())?;
        }
        Ok(out)
    }

    fn held_at<'a>(
        &self,
        notes: &'a [NoteSourceRecord],
        tick: LocalNoteTick,
        held: &mut Vec<&'a NoteSourceRecord>,
        ledger: &mut Ledger<'_>,
    ) -> Result<(), ExecutionError> {
        let mut required = 0;
        for source in notes {
            ledger.charge(Some(self.node))?;
            let end = source
                .duration()
                .map(|duration| {
                    source
                        .onset()
                        .get()
                        .checked_add(i128::from(duration.as_u64()))
                        .ok_or_else(|| self.arithmetic())
                })
                .transpose()?;
            if source.onset() <= tick && end.is_none_or(|end| tick.get() < end) {
                required += 1;
                if held.len() < 16 {
                    held.push(source);
                }
            }
        }
        if required > 16 {
            return Err(NoteTransformError::FanOut {
                node: self.node,
                required: NoteMaterialCount::new(required),
                capacity: NoteMaterialCount::new(16),
            }
            .into());
        }
        Ok(())
    }

    fn integer_step(
        &self,
        arp: &Arpeggiator,
        anchor: LocalNoteTick,
        tick: LocalNoteTick,
    ) -> Result<Option<Step>, ExecutionError> {
        let length = tick_rate(arp.rate)
            .ok_or_else(|| self.arithmetic())?
            .as_u64();
        let relative = tick
            .get()
            .checked_sub(anchor.get())
            .ok_or_else(|| self.arithmetic())?;
        let index = relative.div_euclid(i128::from(length));
        let swing = gated_gap(length, arp.swing).ok_or_else(|| self.arithmetic())? / 2;
        let offset = if index.rem_euclid(2) == 0 { 0 } else { swing };
        // A negative base may lie just below i128::MIN while its positive
        // swing offset puts the actual onset in range. Match by remainder;
        // forming the unrepresentable unswung base would silently lose it.
        if relative.rem_euclid(i128::from(length)) != i128::from(offset) {
            return Ok(None);
        }
        let gap = if index.rem_euclid(2) == 0 {
            u128::from(length) + u128::from(swing)
        } else {
            u128::from(length) - u128::from(swing)
        };
        let gate = gated_gap(length, arp.gate)
            .ok_or_else(|| self.arithmetic())?
            .max(1);
        let duration = u64::try_from(u128::from(gate).min(gap)).map_err(|_| self.arithmetic())?;
        Ok(Some(Step {
            index: StepIndex(index),
            duration: TickSpan::new(duration),
        }))
    }

    fn sample_clock(
        &self,
        point: ProjectClockPoint,
        queries: &mut ClockSamples,
    ) -> Result<f64, ExecutionError> {
        if let Some(value) = queries.get(point) {
            return Ok(value.as_f64());
        }
        let value = self
            .clock
            .ok_or_else(|| self.error(ArpeggiatorError::Precision))?
            .seconds_at(point)
            .map_err(|e| self.error(PlacementNoteClockError::from(e)))?;
        if !queries.record(point, value) {
            return Err(self.error(ArpeggiatorError::Precision));
        }
        Ok(value.as_f64())
    }
    fn brackets(
        &self,
        tick: LocalNoteTick,
        queries: &mut ClockSamples,
    ) -> Result<(f64, f64), ExecutionError> {
        let local = tick;
        let binding = self.binding;
        let before = self.sample_clock(
            binding.before_half(local).map_err(|e| self.error(e))?,
            queries,
        )?;
        let _middle =
            self.sample_clock(binding.at_tick(local).map_err(|e| self.error(e))?, queries)?;
        let after = self.sample_clock(
            binding.after_half(local).map_err(|e| self.error(e))?,
            queries,
        )?;
        Ok((before, after))
    }

    fn physical_step(
        &self,
        arp: &Arpeggiator,
        anchor: LocalNoteTick,
        tick: LocalNoteTick,
        rate: ArpMilliHertz,
        ledger: &mut Ledger<'_>,
        queries: &mut ClockSamples,
    ) -> Result<Option<Step>, ExecutionError> {
        const LAST: i64 = (1_i64 << 53) - 4;
        let period = 1000.0 / f64::from(rate.get().max(1));
        let origin = self.sample_clock(
            self.binding.at_tick(anchor).map_err(|e| self.error(e))?,
            queries,
        )?;
        let swing = f64::from(arp.swing.as_normalized().as_f32()) * 0.5;
        let pulse = |index: i64| -> Result<f64, ExecutionError> {
            let ordinal =
                exact_index(index).ok_or_else(|| self.error(ArpeggiatorError::IndexDomain))?;
            let shifted = ordinal + if index.rem_euclid(2) == 0 { 0.0 } else { swing };
            let value = origin + shifted * period;
            if !value.is_finite() {
                return Err(self.error(ArpeggiatorError::Precision));
            }
            Ok(value)
        };
        let (before, after) = self.brackets(tick, queries)?;
        // The pulse sequence is nondecreasing: exact increasing integer indices,
        // an odd offset <= 0.5, then positive multiply and addition. Do not
        // binary-search the potentially nonmonotone Core ramp conversion.
        let mut low = if arp.continuous_phase { -LAST } else { 0 };
        if arp.continuous_phase && before < pulse(-LAST)? {
            return Err(self.error(ArpeggiatorError::IndexDomain));
        }
        let mut high = LAST + 1;
        while low < high {
            ledger.charge(Some(self.node))?;
            let middle = low + (high - low) / 2;
            if pulse(middle)? < before {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low > LAST {
            return Err(self.error(ArpeggiatorError::IndexDomain));
        }
        if arp.continuous_phase && low == -LAST && pulse(low - 1)? >= before {
            return Err(self.error(ArpeggiatorError::IndexDomain));
        }
        let value = pulse(low)?;
        if value >= after {
            return Ok(None);
        }
        let next = pulse(low + 1)?;
        if next < after {
            return Err(self.error(ArpeggiatorError::Collision { at: tick }));
        }
        let ordinal = exact_index(low).ok_or_else(|| self.error(ArpeggiatorError::IndexDomain))?;
        if low.rem_euclid(2) != 0 && swing > 0.0 && ordinal + swing == ordinal {
            return Err(self.error(ArpeggiatorError::Precision));
        }
        let gate = value + period * f64::from(arp.gate.as_normalized().as_f32());
        if !gate.is_finite() || next <= value {
            return Err(self.error(ArpeggiatorError::Precision));
        }
        let end_time = gate.min(next);
        let mut end_tick = tick.get();
        let mut bracket = (before, after);
        while end_time >= bracket.1 {
            ledger.charge(Some(self.node))?;
            end_tick = end_tick.checked_add(1).ok_or_else(|| self.arithmetic())?;
            let next_bracket = self.brackets(LocalNoteTick::new(end_tick), queries)?;
            if next_bracket.0 != bracket.1 {
                return Err(self.error(ArpeggiatorError::Precision));
            }
            bracket = next_bracket;
        }
        if end_time < bracket.0 {
            return Err(self.error(ArpeggiatorError::Precision));
        }
        let duration = u64::try_from(
            end_tick
                .checked_sub(tick.get())
                .ok_or_else(|| self.arithmetic())?
                .max(1),
        )
        .map_err(|_| self.arithmetic())?;
        Ok(Some(Step {
            index: StepIndex(i128::from(low)),
            duration: TickSpan::new(duration),
        }))
    }

    fn emit_step(
        &self,
        arp: &Arpeggiator,
        held: &mut [&NoteSourceRecord],
        selection: StepSelection,
        out: &mut Vec<NoteSourceRecord>,
        ledger: &mut Ledger<'_>,
    ) -> Result<(), ExecutionError> {
        let StepSelection {
            anchor,
            phase,
            at,
            step,
        } = selection;
        match arp.mode {
            ArpMode::Up | ArpMode::UpDown => held.sort_by_key(|n| n.pitch().as_u8()),
            ArpMode::Down | ArpMode::DownUp => {
                held.sort_by_key(|n| std::cmp::Reverse(n.pitch().as_u8()))
            }
            _ => {}
        }
        let count = u32::try_from(held.len()).map_err(|_| self.arithmetic())?;
        let octaves = u32::from(arp.octaves.effective().get());
        let total = count * octaves;
        if arp.mode == ArpMode::Chord {
            let octave = small_mod(step.index, octaves).ok_or_else(|| self.arithmetic())?;
            for source in held.iter() {
                self.emit(
                    arp,
                    source,
                    Voice {
                        at,
                        duration: step.duration,
                        position: octave,
                        cycle: octaves,
                        interval: i16::try_from(octave * 12).map_err(|_| self.arithmetic())?,
                        ordinal: EmissionOrdinal::new(0),
                    },
                    out,
                    ledger,
                )?;
            }
            return Ok(());
        }
        if arp.mode == ArpMode::Custom {
            let length = u32::try_from(arp.custom.len()).map_err(|_| self.arithmetic())?;
            if length == 0 {
                return Ok(());
            }
            let cycle = length * octaves;
            let pos = small_mod(step.index, cycle).ok_or_else(|| self.arithmetic())?;
            let offset = arp
                .custom
                .get(usize::try_from(pos % length).map_err(|_| self.arithmetic())?)
                .ok_or_else(|| self.arithmetic())?
                .get();
            let source = held
                .iter()
                .filter(|n| n.onset() == anchor)
                .min_by_key(|n| n.pitch().as_u8())
                .ok_or_else(|| self.arithmetic())?;
            let interval = i16::from(offset)
                + i16::try_from(12 * (pos / length)).map_err(|_| self.arithmetic())?;
            return self.emit(
                arp,
                source,
                Voice {
                    at,
                    duration: step.duration,
                    position: pos,
                    cycle,
                    interval,
                    ordinal: EmissionOrdinal::new(0),
                },
                out,
                ledger,
            );
        }
        let cycle = if matches!(arp.mode, ArpMode::UpDown | ArpMode::DownUp) && total > 1 {
            2 * total - 2
        } else {
            total
        };
        let pos = small_mod(step.index, cycle).ok_or_else(|| self.arithmetic())?;
        let member = if arp.mode == ArpMode::Random {
            let source = held.first().ok_or_else(|| self.arithmetic())?;
            let bound = NonZeroU32::new(total).ok_or_else(|| self.arithmetic())?;
            self.random.arpeggiator_choice(
                ArpRandomKey {
                    namespace: self.document.data().allocation.namespace(),
                    placement: self.binding.placement(),
                    pattern: source.occurrence().pattern(),
                    host: self.host,
                    node: self.node,
                    trigger: at,
                    anchor: phase,
                },
                bound,
            )
        } else if pos >= total {
            2 * total - 2 - pos
        } else {
            pos
        };
        let source = held
            .get(usize::try_from(member % count).map_err(|_| self.arithmetic())?)
            .ok_or_else(|| self.arithmetic())?;
        self.emit(
            arp,
            source,
            Voice {
                at,
                duration: step.duration,
                position: pos,
                cycle,
                interval: i16::try_from(12 * (member / count)).map_err(|_| self.arithmetic())?,
                ordinal: EmissionOrdinal::new(0),
            },
            out,
            ledger,
        )
    }

    fn emit(
        &self,
        arp: &Arpeggiator,
        source: &NoteSourceRecord,
        voice: Voice,
        out: &mut Vec<NoteSourceRecord>,
        ledger: &mut Ledger<'_>,
    ) -> Result<(), ExecutionError> {
        let Voice {
            at,
            duration,
            position,
            cycle,
            interval,
            ordinal,
        } = voice;
        let midi = i16::from(source.pitch().as_u8()) + interval;
        let pitch = u8::try_from(midi)
            .ok()
            .and_then(|v| MidiNote::new(v).ok())
            .ok_or(NoteTransformError::Pitch {
                node: self.node,
                origin: source.occurrence().origin(),
            })?;
        let mut velocity = source.velocity().as_unit().as_normalized().as_f32();
        if cycle > 1 && arp.velocity != ArpVelocity::AsPlayed {
            let t = f32::from(u16::try_from(position).map_err(|_| self.arithmetic())?)
                / f32::from(u16::try_from(cycle - 1).map_err(|_| self.arithmetic())?);
            let factor = if arp.velocity == ArpVelocity::RampUp {
                0.4 + 0.6 * t
            } else {
                0.4 + 0.6 * (1.0 - t)
            };
            velocity *= factor;
        }
        let velocity =
            NoteVelocity::new(UnitValue::try_from(velocity).map_err(|_| self.arithmetic())?);
        let occurrence = self
            .document
            .append_note_emission(
                source.occurrence(),
                EmissionStep::Node {
                    host: self.host,
                    node: self.node,
                    role: EmissionRole::ArpeggiatorVoice {
                        step_tick: at,
                        voice: ordinal,
                    },
                },
            )
            .map_err(|cause| NoteTransformError::Occurrence {
                node: self.node,
                cause,
            })?;
        let mut note = NoteSourceRecord::generated(occurrence, at, duration, pitch, velocity);
        note.set_legato(arp.legato);
        ledger.emit(out, note, Some(self.node))?;
        Ok(())
    }
}

fn small_mod(index: StepIndex, modulus: u32) -> Option<u32> {
    let modulus = NonZeroU32::new(modulus)?;
    u32::try_from(index.0.rem_euclid(i128::from(modulus.get()))).ok()
}

fn exact_index(index: i64) -> Option<f64> {
    let magnitude = index.unsigned_abs();
    if magnitude > (1_u64 << 53) - 2 {
        return None;
    }
    let value = f64::from(u32::try_from(magnitude >> 32).ok()?) * 4_294_967_296.0
        + f64::from(u32::try_from(magnitude & 0xffff_ffff).ok()?);
    Some(if index < 0 { -value } else { value })
}
fn tick_rate(rate: ArpRate) -> Option<TickSpan> {
    Some(TickSpan::new(match rate {
        ArpRate::Quarter => 960,
        ArpRate::QuarterDotted => 1440,
        ArpRate::QuarterTriplet => 640,
        ArpRate::Eighth => 480,
        ArpRate::EighthDotted => 720,
        ArpRate::EighthTriplet => 320,
        ArpRate::Sixteenth => 240,
        ArpRate::SixteenthDotted => 360,
        ArpRate::SixteenthTriplet => 160,
        ArpRate::ThirtySecond => 120,
        ArpRate::ThirtySecondDotted => 180,
        ArpRate::ThirtySecondTriplet => 80,
        ArpRate::Ticks(length) => length.as_u64().max(1),
        ArpRate::MilliHertz(_) => return None,
    }))
}
