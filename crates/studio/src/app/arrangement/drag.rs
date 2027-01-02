//! Clip gestures propose edits locally. Release publishes one native transaction.
use super::*;
use crate::app::curves::bindings;
use crate::{components::interval::Geometry, document::Error};
use perty_project::{
    authoring::operations::{AtomicEdit, MusicalEdit},
    document::ProjectCandidate,
};

/// The row of a clip, the clip as it would be, and how long it is then.
type Proposed = (usize, PatternPlacement, TickSpan);

pub(super) struct Drag {
    pub pressed: Point,
    pub pointer: Point,
    /// Not a click.
    pub moved: bool,
    pub preview: Vec<Proposed>,
    pub held: PlacementId,
    pub grid: Geometry,
    /// The bar and the row at the press, and under the pointer.
    pub anchor: (u64, u32),
    pub target: Option<(u64, u32)>,
    pub resize: Option<PlacementId>,
    pub copy: Option<Mode>,
    pub revision: ProjectRevision,
}

pub(in crate::app) fn replace(p: &PatternPlacement) -> Op {
    Op::Musical(MusicalEdit::SetPlacement {
        placement: p.id,
        track: p.track,
        start: p.start,
        length_override: p.length_override,
        loop_mode: p.loop_mode,
        transpose: p.transpose,
        gain: p.gain,
    })
}

/// The clip as `p` has it. On a track with another instrument, its automation goes to the
/// modules that the pattern's clips there have.
pub(in crate::app) fn relocated(data: &ProjectCandidate, p: &PatternPlacement) -> Vec<Op> {
    let mut ops = vec![replace(p)];
    let to = bindings::instrument(data, p.track).map(|instrument| instrument.id);
    ops.extend(bindings::moved(data, p, to));
    ops
}

pub(super) fn adjust(owner: &SongOwner, id: PlacementId, action: &str) -> Result<(), Error> {
    use perty_core::units::{Gain, Semitones};
    use perty_project::values::{LinearGain, Transpose};
    let snapshot = owner.borrow().core.snapshot();
    let mut p = snapshot
        .document()
        .data()
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(p) if p.id == id => Some(p.clone()),
            _ => None,
        })
        .ok_or("Select a pattern placement")?;
    match action {
        "repeat" => {
            p.loop_mode = if p.loop_mode == LoopMode::Clip {
                LoopMode::Repeat
            } else {
                LoopMode::Clip
            }
        }
        "up" | "down" => {
            p.transpose = Transpose::try_from(Semitones::new(
                p.transpose.as_semitones().as_f32() + if action == "up" { 1. } else { -1. },
            )?)?
        }
        "louder" | "softer" => {
            p.gain = LinearGain::try_from(Gain::new(
                p.gain.as_gain().as_f32() + if action == "louder" { 0.1 } else { -0.1 },
            )?)?
        }
        "natural" => p.length_override = None,
        _ => return Err("Unknown clip action".into()),
    }
    owner.borrow_mut().apply(replace(&p))
}

impl Timeline {
    /// A clip and its row.
    fn clip(&self, id: PlacementId) -> Option<(usize, &Clip)> {
        let mut rows = self.rows.iter().enumerate();
        rows.find_map(|(index, row)| {
            let clip = row.cells.iter().find(|clip| clip.placement.id == id)?;
            Some((index, clip))
        })
    }

    /// How far the held clip moves, in ticks. The other clips go with it.
    fn moved(&self, d: &Drag, to: u64) -> Result<i64, Error> {
        let (_, held) = self.clip(d.held).ok_or("Dragged clip unavailable")?;
        let start = held.placement.start;
        let bars = i64::try_from(to)? - i64::try_from(d.anchor.0)?;
        let bar = self.bars.at(start).index.checked_add_signed(bars);
        let to = bars::carried(
            &self.bars,
            start,
            bar.ok_or("Keep all clips inside the song")?,
        );
        Ok(i64::try_from(to.as_u64())? - i64::try_from(start.as_u64())?)
    }

    /// How long a clip is when its end goes to that of a bar.
    fn resized(&self, d: &Drag, clip: &Clip, bar: u64) -> Result<TickSpan, Error> {
        if !d.moved {
            return Ok(clip.length);
        }
        let end = self.bars.bar(bar).end.as_u64();
        let length = end.checked_sub(clip.placement.start.as_u64());
        let length = length.filter(|ticks| *ticks > 0);
        Ok(TickSpan::new(length.ok_or("Drag past the clip start")?))
    }

    fn proposal(&self, d: &Drag) -> Result<Vec<Proposed>, Error> {
        let (x, y) = d.target.ok_or("Drop inside the timeline")?;
        if let Some(id) = d.resize {
            let Some((row, clip)) = self.clip(id) else {
                return Ok(Vec::new());
            };
            let (mut p, length) = (clip.placement.clone(), self.resized(d, clip, x)?);
            p.length_override = Some(length);
            return Ok(vec![(row, p, length)]);
        }
        let delta = self.moved(d, x)?;
        let mut edits = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            for c in &row.cells {
                let mut p = c.placement.clone();
                if !self.marked.contains(&p.id) {
                    continue;
                }
                let row_index =
                    usize::try_from(i64::try_from(i)? + i64::from(y) - i64::from(d.anchor.1))
                        .map_err(|_| "Keep all clips on tracks")?;
                p.track = self
                    .rows
                    .get(row_index)
                    .ok_or("Keep all clips on tracks")?
                    .id;
                p.start = SongTick::new(
                    p.start
                        .as_u64()
                        .checked_add_signed(delta)
                        .ok_or("Keep all clips inside the song")?,
                );
                edits.push((row_index, p, c.length));
            }
        }
        Ok(edits)
    }
    pub(super) fn commit_drag(&self, d: &Drag) -> Result<Option<(PlacementId, PatternId)>, Error> {
        if self.grid.get() != Some(d.grid)
            || self.owner.borrow().core.snapshot().revision() != d.revision
        {
            return Err("Timeline changed during drag".into());
        }
        // An edge can lie inside a bar, and then moves to the end of it.
        if d.resize.is_none() && d.target == Some(d.anchor) {
            return Ok(None);
        }
        let edits = self.proposal(d)?;
        if let (Some(id), [(_, _, length)]) = (d.resize, &edits[..])
            && (self.clip(id)).is_some_and(|(_, clip)| clip.length == *length)
        {
            return Ok(None);
        }
        let mut ops = Vec::new();
        let mut destination = None;
        let snapshot = self.owner.borrow().core.snapshot();
        for (row, p, length) in &edits {
            if length.as_u64() == 0 {
                return Err("Clip length must be positive".into());
            }
            let end = p
                .start
                .as_u64()
                .checked_add(length.as_u64())
                .ok_or("Clip extends past song range")?;
            for other in &self.rows[*row].cells {
                if d.copy.is_none()
                    && edits
                        .iter()
                        .any(|(_, item, _)| item.id == other.placement.id)
                {
                    continue;
                }
                if other.placement.start == p.start
                    || other.placement.start.as_u64() < end
                        && p.start.as_u64()
                            < other
                                .placement
                                .start
                                .as_u64()
                                .saturating_add(other.length.as_u64())
                {
                    return Err("Destination occupied".into());
                }
            }
            if let Some(mode) = d.copy {
                if p.id == d.held {
                    destination = Some((
                        Slot {
                            track: p.track,
                            start: p.start,
                        },
                        *length,
                    ));
                }
                edit::append(&snapshot, p, mode, &mut ops)?;
            } else {
                ops.extend(relocated(snapshot.document().data(), p));
            }
        }
        if ops.is_empty() || (d.copy.is_some() && destination.is_none()) {
            return Err("Dragged clip unavailable".into());
        }
        self.owner.borrow_mut().apply_all(AtomicEdit::new(ops))?;
        let Some((slot, length)) = destination else {
            return Ok(None);
        };
        let after = self.owner.borrow().core.snapshot();
        // Locate the new placement at the validated destination, never by vector order.
        if let edit::Occupancy::Clip(id) = slot.occupancy(&after, length)
            && let Some(pattern) =
                after
                    .document()
                    .data()
                    .placements
                    .iter()
                    .find_map(|entry| match entry {
                        Placement::Pattern(p) if p.id == id => Some(p.pattern),
                        _ => None,
                    })
        {
            return Ok(Some((id, pattern)));
        }
        Err("Copy committed but could not be located".into())
    }
    pub(super) fn draw_drag(&self, p: &mut Painter) -> Result<(), DrawError> {
        let Some(d) = &self.drag else { return Ok(()) };
        let g = d.grid;
        let color = p.color(ColorRole::Primary);
        p.with_clip(g.body, |p| -> Result<(), DrawError> {
            for (row, item, length) in &d.preview {
                let x = bars::x(g, item.start);
                let width = g.width() * column(length.as_u64()) as f32;
                p.draw_shape(
                    Rect::new(x, g.y(*row as u32), width, g.height)?,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(color.scale_alpha(0.25)?).with_border(Length::from(2), color),
                )?;
            }
            Ok(())
        })
    }
    pub(super) fn preview_drag(
        &mut self,
        cx: &EventContext,
        mut d: Drag,
    ) -> Result<(), RuntimeError> {
        d.preview = match self.proposal(&d) {
            Ok(items) => items,
            Err(e) => {
                self.tip
                    .show(cx, d.pointer, format!("Cannot place selection\n{e}"))?;
                Vec::new()
            }
        };
        if let Some((_, item, length)) = d.preview.iter().find(|(_, item, _)| item.id == d.held) {
            let action = match d.copy {
                Some(Mode::Copy) => "Copy",
                Some(Mode::Link) => "Link",
                None if d.resize.is_some() => "Resize",
                None => "Move",
            };
            let title = format!(
                "{action} P{}  ·  Track {}  ·  {:?}",
                item.pattern.as_u64(),
                item.track.as_u64(),
                item.loop_mode
            );
            let detail = interval(&self.bars, item.start, length.as_u64());
            self.tip.show(cx, d.pointer, format!("{title}\n{detail}"))?;
        }
        self.drag = Some(d);
        Ok(())
    }
}
