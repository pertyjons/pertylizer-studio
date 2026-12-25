//! A note gesture that stays local until release.
use super::*;

pub(super) struct Drag {
    pub(super) revision: ProjectRevision,
    pub(super) pattern: PatternId,
    pub(super) original: Option<(NoteId, Tone)>,

    pub(super) zone: Zone,
    pub(super) anchor: Tone,
    pub(super) geometry: Geometry,
    pub(super) preview: Option<Tone>,
}

impl Drag {
    pub(super) fn proposed(&self, cell: Tone) -> Option<Tone> {
        let Some((_, tone)) = self.original else {
            let start = self.anchor.start.min(cell.start);
            let end = self.anchor.end().max(cell.end());
            return Some(Tone {
                start,
                length: TickSpan::new(end.as_u64() - start.as_u64()),
                pitch: self.anchor.pitch,
                velocity: self.anchor.velocity,
            });
        };
        if self.anchor.start == cell.start
            && (self.zone != Zone::Body || cell.pitch == self.anchor.pitch)
        {
            return Some(tone);
        }
        if self.zone == Zone::Start {
            let length = tone
                .end()
                .as_u64()
                .saturating_sub(cell.start.as_u64())
                .max(cell.length.as_u64())
                .min(tone.end().as_u64());
            Some(Tone {
                start: ClipTick::new(tone.end().as_u64() - length),
                length: TickSpan::new(length),
                ..tone
            })
        } else if self.zone == Zone::End {
            let length = cell
                .end()
                .as_u64()
                .saturating_sub(tone.start.as_u64())
                .max(cell.length.as_u64());
            Some(Tone {
                length: TickSpan::new(length),
                ..tone
            })
        } else {
            Some(Tone {
                start: ClipTick::new(
                    tone.start
                        .as_u64()
                        .checked_add(cell.start.as_u64())?
                        .checked_sub(self.anchor.start.as_u64())?,
                ),
                pitch: cell.pitch,
                ..tone
            })
        }
    }
}
