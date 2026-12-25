//! All timing arithmetic is in ticks. Check the selection before bounded timing arithmetic.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Quantize,
    Humanize,
    Transpose,
    Reverse,
    Stretch,
    Velocity,
}

impl Tool {
    // Field order also defines the numeric widget inputs below.
    pub(super) fn fields(self) -> &'static [(&'static str, i64, i64, i64)] {
        match self {
            Self::Quantize => &[("Strength %", 0, 100, 100), ("Swing %", 0, 100, 0)],
            Self::Humanize => &[
                ("Timing (ticks)", 0, 960, 12),
                ("Velocity ±", 0, 127, 6),
                ("Length (ticks)", 0, 960, 8),
                ("Seed", 0, 65535, 1),
            ],
            Self::Transpose => &[("Semitones", -127, 127, 1), ("Octaves", -10, 10, 0)],
            Self::Reverse => &[],
            Self::Stretch => &[("Time %", 1, 800, 75)],
            Self::Velocity => &[
                ("Scale %", 0, 400, 80),
                ("Offset", -127, 127, 0),
                ("Ramp end ±", -127, 127, 0),
            ],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Settings {
    tool: Tool,
    grid: TickSpan,
    inputs: [i64; 4],
}

impl Settings {
    pub(super) fn shows_velocity(self) -> bool {
        matches!(self.tool, Tool::Velocity | Tool::Humanize)
    }
    pub(super) fn new(tool: Tool, grid: TickSpan, inputs: [i64; 4]) -> Result<Self, Error> {
        if grid.as_u64() == 0
            || grid > phrase::BAR
            || tool
                .fields()
                .iter()
                .zip(inputs)
                .any(|((_, min, max, _), n)| !(*min..=*max).contains(&n))
        {
            return Err("Invalid transform settings".into());
        }
        Ok(Self { tool, grid, inputs })
    }

    pub(super) fn changes(self, bar: &Bar, ids: &BTreeSet<NoteId>) -> Result<Changes, Error> {
        let selected = bar.notes.iter().filter(|(id, _)| ids.contains(id));
        if ids.is_empty() || selected.clone().count() != ids.len() {
            return Err("Select notes in the Piano Roll".into());
        }
        if selected
            .clone()
            .any(|(_, n)| n.end().as_u64() > bar.length.as_u64() || n.length.as_u64() == 0)
        {
            return Err("Use individual fields to edit notes extending beyond the pattern".into());
        }
        let first = selected
            .clone()
            .map(|(_, n)| n.start)
            .min()
            .ok_or("Select notes")?;
        let last = selected
            .clone()
            .map(|(_, n)| n.start)
            .max()
            .ok_or("Select notes")?;
        let end = selected
            .clone()
            .map(|(_, n)| n.end())
            .max()
            .ok_or("Select notes")?;
        let mut changes = Changes::new();
        for &(id, original) in selected {
            let mut n = original;
            let start = n.start.as_u64();
            let length = n.length.as_u64();
            let velocity = n.velocity.as_unit().as_normalized().as_f32();
            match self.tool {
                Tool::Quantize => {
                    let [strength, swing, ..] = self.inputs;
                    let grid = self.grid.as_u64();
                    let base = start / (2 * grid) * (2 * grid);
                    let offbeat = base + grid + (grid * u64::try_from(swing)? + 100) / 200;
                    let target = [base, offbeat, base + 2 * grid]
                        .into_iter()
                        .min_by_key(|t| t.abs_diff(start))
                        .ok_or("Missing grid")?;
                    let strength = u64::try_from(strength)?;
                    n.start =
                        ClipTick::new((start * (100 - strength) + target * strength + 50) / 100);
                }
                Tool::Humanize => {
                    let [timing, amount, duration, seed] = self.inputs;
                    // Sample only legal offsets, including at the first and last tick.
                    let draw = |channel: u8, low: i64, high: i64| -> Result<i64, Error> {
                        let mut hash = DefaultHasher::new();
                        (seed, id, channel).hash(&mut hash);
                        Ok(low + i64::try_from(hash.finish() % u64::try_from(high - low + 1)?)?)
                    };
                    let slack = bar.length.as_u64() - n.end().as_u64();
                    let dt = draw(
                        0,
                        (-timing).max(-i64::try_from(start)?),
                        timing.min(i64::try_from(slack)?),
                    )?;
                    n.start = ClipTick::new(start.checked_add_signed(dt).ok_or("Invalid start")?);
                    let dl = draw(
                        1,
                        (-duration).max(1 - i64::try_from(length)?),
                        duration.min(i64::try_from(slack)? - dt),
                    )?;
                    n.length =
                        TickSpan::new(length.checked_add_signed(dl).ok_or("Invalid length")?);
                    n.velocity = level(
                        velocity + f32::from(i16::try_from(draw(2, -amount, amount)?)?) / 127.,
                    )?;
                }
                Tool::Transpose => {
                    let [semitones, octaves, ..] = self.inputs;
                    n.pitch = MidiNote::new(
                        u8::try_from(i64::from(n.pitch.as_u8()) + semitones + 12 * octaves)
                            .map_err(|_| "Pitch outside MIDI range")?,
                    )?;
                }
                Tool::Reverse => {
                    n.start = ClipTick::new(first.as_u64() + end.as_u64() - n.end().as_u64())
                }
                Tool::Stretch => {
                    let [percent, ..] = self.inputs;
                    let scale = u64::try_from(percent)?;
                    let at = |t: u64| first.as_u64() + ((t - first.as_u64()) * scale + 50) / 100;
                    n.start = ClipTick::new(at(start));
                    n.length = TickSpan::new(at(start + length) - at(start));
                }
                Tool::Velocity => {
                    let [scale, offset_steps, ramp, ..] = self.inputs;
                    let elapsed = u32::try_from(start - first.as_u64())?;
                    let span = u32::try_from(last.as_u64() - first.as_u64())?.max(1);
                    let offset = f64::from(i16::try_from(offset_steps)?)
                        + f64::from(i16::try_from(ramp)?) * f64::from(elapsed) / f64::from(span);
                    let scaled = f64::from(velocity) * f64::from(i16::try_from(scale)?) / 100.
                        + offset / 127.;
                    // The native velocity is stored at single precision.
                    #[allow(clippy::cast_possible_truncation)]
                    let value = scaled as f32;
                    n.velocity = level(value)?;
                }
            }
            // Auto has no stored length to scale or humanize.
            if bar.note(id)?.duration.is_none() {
                n.length = original.length;
            }
            if n != original {
                changes.insert(id, n);
            }
        }
        if changes.is_empty() {
            return Err("No notes would change".into());
        }
        let mut candidate = bar.clone();
        candidate.notes.retain(|(id, _)| !changes.contains_key(id));
        for (&id, &tone) in &changes {
            candidate.check(tone, None)?;
            candidate.notes.push((id, tone));
        }
        Ok(changes)
    }
}

/// Velocity effects saturate at silence and full scale.
fn level(value: f32) -> Result<NoteVelocity, Error> {
    Ok(NoteVelocity::new(UnitValue::try_from(value.clamp(0., 1.))?))
}

#[cfg(test)]
mod tests;
