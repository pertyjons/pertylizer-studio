//! The figure of an authored ornament, for playback and for editors alike.
use super::*;
use crate::notes::ClipTick;

/// One hit of an ornament, before expression, Note Grids, transposition and the pattern
/// window. A hit may start before the pattern, where it is not heard.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct OrnamentHit {
    pub(super) onset: LocalNoteTick,
    pub(super) duration: Option<TickSpan>,
    pub(super) pitch: MidiNote,
    pub(super) velocity: NoteVelocity,
    pub(super) main: bool,
}

impl OrnamentHit {
    pub const fn onset(&self) -> LocalNoteTick {
        self.onset
    }
    /// None is an automatic length, which only the note itself can have.
    pub const fn duration(&self) -> Option<TickSpan> {
        self.duration
    }
    pub const fn pitch(&self) -> MidiNote {
        self.pitch
    }
    pub const fn velocity(&self) -> NoteVelocity {
        self.velocity
    }
    /// Whether this is the note itself, and not a grace note.
    #[must_use]
    pub const fn is_main(&self) -> bool {
        self.main
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OrnamentError {
    #[error("an ornament has {} hits, but at most {} can play", requested.as_u32(), maximum.as_u32())]
    Count {
        requested: OrnamentHitCount,
        maximum: OrnamentHitCount,
    },
    #[error("the grace notes of an ornament are outside MIDI 0\u{2013}127")]
    Pitch,
    #[error("an ornament is too long")]
    Arithmetic,
}

impl Ornament {
    /// Every hit on a note with these values, in order, as playback expands it. Counts zero
    /// and one give the note itself.
    ///
    /// # Errors
    /// The ornament could not play on such a note.
    pub fn hits(
        &self,
        start: ClipTick,
        duration: Option<TickSpan>,
        pitch: MidiNote,
        velocity: NoteVelocity,
    ) -> Result<Vec<OrnamentHit>, OrnamentError> {
        let main = OrnamentHit {
            onset: LocalNoteTick::new(i128::from(start.as_u64())),
            duration,
            pitch,
            velocity,
            main: true,
        };
        if self.count.as_u32() <= 1 {
            return Ok(vec![main]);
        }
        let figure = Figure::new(self, main)?;
        (0..figure.count()).map(|k| figure.hit(k)).collect()
    }
}

/// An ornament of two or more hits around its main note.
pub(super) struct Figure<'a> {
    ornament: &'a Ornament,
    main: OrnamentHit,
    onsets: OrnamentOnsets,
    spacing: u64,
    start: i128,
}

impl<'a> Figure<'a> {
    pub fn new(ornament: &'a Ornament, main: OrnamentHit) -> Result<Self, OrnamentError> {
        if ornament.count.as_u32() > MAX_SOURCE_ORNAMENT_HITS.as_u32() {
            return Err(OrnamentError::Count {
                requested: ornament.count,
                maximum: MAX_SOURCE_ORNAMENT_HITS,
            });
        }
        let spacing = ornament.spacing.as_u64().max(1);
        let span = ornament
            .checked_span()
            .map_err(|_| OrnamentError::Arithmetic)?
            .as_u64();
        let lead = match ornament.placement {
            OrnamentPlacement::LeadIn => i128::from(span),
            OrnamentPlacement::OnBeat => 0,
        };
        Ok(Self {
            ornament,
            main,
            onsets: ornament_onsets(ornament.spacing_curve, ornament.count.as_u32(), span)?,
            spacing,
            start: main.onset.get() - lead,
        })
    }

    pub const fn count(&self) -> u32 {
        self.ornament.count.as_u32()
    }

    pub fn hit(&self, ordinal: u32) -> Result<OrnamentHit, OrnamentError> {
        let index = usize::try_from(ordinal).map_err(|_| OrnamentError::Arithmetic)?;
        let onsets = self.onsets.as_slice();
        let offset = *onsets.get(index).ok_or(OrnamentError::Arithmetic)?;
        let main = match self.ornament.placement {
            OrnamentPlacement::LeadIn => ordinal + 1 == self.count(),
            OrnamentPlacement::OnBeat => ordinal == 0,
        };
        let mut hit = self.main;
        hit.main = main;
        hit.onset = LocalNoteTick::new(self.start + i128::from(offset));
        hit.velocity = ornament_velocity(
            self.main.velocity,
            self.ornament.dynamics,
            ordinal,
            self.count(),
        )
        .ok_or(OrnamentError::Arithmetic)?;
        if !main {
            hit.pitch = grace_pitch(self.main.pitch, self.ornament).ok_or(OrnamentError::Pitch)?;
            let gap = onsets
                .get(index + 1)
                .map_or(self.spacing, |next| next - offset);
            hit.duration = Some(TickSpan::new(
                gated_gap(gap, self.ornament.grace_gate)
                    .ok_or(OrnamentError::Arithmetic)?
                    .max(1),
            ));
        }
        Ok(hit)
    }
}

// The policy is 64, representable on every supported target.
const ONSET_CAPACITY: usize = MAX_SOURCE_ORNAMENT_HITS.as_u32() as usize;
pub(super) struct OrnamentOnsets {
    values: [u64; ONSET_CAPACITY],
    len: usize,
}
impl OrnamentOnsets {
    pub(super) fn as_slice(&self) -> &[u64] {
        &self.values[..self.len]
    }
}
/// Exact rational rounding followed by strict monotonic endpoint-preserving
/// spacing. Products fit u128: span <= u64::MAX and count <= 64.
pub(super) fn ornament_onsets(
    curve: OrnamentSpacing,
    count: u32,
    span: u64,
) -> Result<OrnamentOnsets, OrnamentError> {
    let len = usize::try_from(count).map_err(|_| OrnamentError::Arithmetic)?;
    if !(2..=ONSET_CAPACITY).contains(&len) || span < u64::from(count - 1) {
        return Err(OrnamentError::Arithmetic);
    }
    let d = u128::from(count - 1);
    let mut out = OrnamentOnsets {
        values: [0; ONSET_CAPACITY],
        len,
    };
    let mut previous = None;
    for k in 0..count {
        let k128 = u128::from(k);
        let (numerator, denominator) = match curve {
            OrnamentSpacing::Even => (k128, d),
            OrnamentSpacing::Accelerate => (2 * k128 * d - k128 * k128, d * d),
            OrnamentSpacing::Decelerate => (k128 * k128, d * d),
        };
        let product = u128::from(span) * numerator;
        let rounded = (product + denominator / 2) / denominator;
        let rounded = u64::try_from(rounded).map_err(|_| OrnamentError::Arithmetic)?;
        let lower = previous.map_or(0, |p| p + 1);
        let upper = span - u64::from(count - 1 - k);
        let onset = rounded.clamp(lower, upper);
        let index = usize::try_from(k).map_err(|_| OrnamentError::Arithmetic)?;
        *out.values.get_mut(index).ok_or(OrnamentError::Arithmetic)? = onset;
        previous = Some(onset);
    }
    Ok(out)
}

/// Exact floor of gap * binary32 gate. Very small subnormal gates have a shift
/// >= 128, whose exact product floor is zero (the product has at most 88 bits).
pub(crate) fn gated_gap(gap: u64, gate: UnitValue) -> Option<u64> {
    let bits = gate.as_normalized().as_f32().to_bits();
    let exponent = (bits >> 23) & 255;
    let fraction = bits & 0x7f_ffff;
    let (mantissa, shift) = if exponent == 0 {
        (fraction, 149)
    } else {
        (fraction | 0x80_0000, 150 - exponent)
    };
    let product = u128::from(gap) * u128::from(mantissa);
    u64::try_from(product.checked_shr(shift).unwrap_or(0)).ok()
}

fn ornament_velocity(
    source: NoteVelocity,
    dynamics: OrnamentDynamics,
    k: u32,
    count: u32,
) -> Option<NoteVelocity> {
    let t = f32::from(u8::try_from(k).ok()?) / f32::from(u8::try_from(count - 1).ok()?);
    let factor = match dynamics {
        OrnamentDynamics::Flat => 1.0,
        OrnamentDynamics::Crescendo => 0.35 + (1.0 - 0.35) * t,
        OrnamentDynamics::Decrescendo => 1.0 - (1.0 - 0.35) * t,
    };
    UnitValue::try_from(source.as_unit().as_normalized().as_f32() * factor)
        .ok()
        .map(NoteVelocity::new)
}

#[allow(clippy::cast_possible_truncation)] // Rounded value is integral and checked within [-127, 127].
fn grace_pitch(source: MidiNote, ornament: &Ornament) -> Option<MidiNote> {
    let offset = libm::roundf(ornament.pitch_offset.as_semitones().as_f32());
    if !(-127.0..=127.0).contains(&offset) {
        return None;
    }
    let midi = i16::from(source.as_u8()) + offset as i16;
    let midi = u8::try_from(midi).ok()?;
    MidiNote::new(midi).ok()
}
