//! Edits of the ornament of a note, and where its hits are.
use super::*;
use perty_project::notes::{
    Ornament, OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing,
};

/// Two quick grace notes after the note, so that they are heard on every note, also on the
/// first of the pattern.
fn usual() -> Result<Ornament, Error> {
    Ok(Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(120),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::OnBeat,
        pitch_offset: PitchOffset::try_from(Semitones::new(0.)?)?,
        grace_gate: UnitValue::try_from(0.8)?,
    })
}

pub(in crate::app::roll) fn switch(draft: &mut NoteDraft, on: bool) -> Result<(), Error> {
    if on {
        of(draft)?;
    } else {
        draft.ornament = None;
    }
    Ok(())
}

/// The ornament of the draft, which gets the usual one if it has none.
pub(in crate::app::roll) fn of(draft: &mut NoteDraft) -> Result<&mut Ornament, Error> {
    Ok(match &mut draft.ornament {
        Some(ornament) => ornament,
        none => none.insert(usual()?),
    })
}

/// Whether the ornament can play on a note like `tone`.
pub(in crate::app) fn check(ornament: Option<&Ornament>, tone: Tone) -> Result<(), Error> {
    if let Some(ornament) = ornament {
        ornament
            .hits(tone.start, None, tone.pitch, tone.velocity)
            .map_err(|error| format!("Ornament refused: {error}"))?;
    }
    Ok(())
}

/// The grace notes of a pattern.
#[derive(Default)]
pub(in crate::app::roll) struct Hits {
    pub heard: Vec<Tone>,
    /// The pitches of hits that would start before the pattern.
    pub early: BTreeSet<MidiNote>,
}

impl Hits {
    /// Adds the grace notes of a note in a pattern of `length`. An ornament that cannot play
    /// adds nothing.
    pub fn add(&mut self, ornament: &Ornament, tone: Tone, length: TickSpan) {
        let hits = ornament.hits(tone.start, None, tone.pitch, tone.velocity);
        for hit in hits.into_iter().flatten().filter(|hit| !hit.is_main()) {
            if hit.onset().get() < 0 {
                self.early.insert(hit.pitch());
            } else if let Ok(start) = u64::try_from(hit.onset().get())
                && start < length.as_u64()
                && let Some(duration) = hit.duration()
            {
                self.heard.push(Tone {
                    start: ClipTick::new(start),
                    length: duration,
                    pitch: hit.pitch(),
                    velocity: hit.velocity(),
                });
            }
        }
    }
}
