//! Browser drops use the same timeline coordinates and document edits as clicks.
use super::roll::panels::source::{Item, Transfer};
use super::*;
use crate::app::curves::bindings;
use crate::components::status::Message;
use perty_project::{authoring::operations::AtomicEdit, identity::InstrumentId};

// Even a forbidden drop must keep the timeline still under the pointer.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Preview {
    Idle,
    Forbidden,
    Target(Rect),
}

enum Target {
    Bar(Slot, PatternId, Mode),
    Header(TrackId, InstrumentId),
}

impl Timeline {
    fn target(&self, at: Point, payload: Transfer) -> Result<Option<(Target, Rect)>, RuntimeError> {
        let Some(g) = self.grid.get() else {
            return Ok(None);
        };
        let snapshot = self.owner.borrow().core.snapshot();
        if self.page.as_ref().map(|p| p.revision) != Some(payload.revision)
            || snapshot.revision() != payload.revision
        {
            return Ok(None);
        }
        let Some((column, index)) = g.cell(Point::new(at.x().max(LEFT), at.y())?) else {
            return Ok(None);
        };
        let Some(row) = self.rows.get(index as usize) else {
            return Ok(None);
        };
        let y = g.y(index);
        match payload.item {
            Item::Pattern(id) if at.x() >= LEFT => {
                let Some(pattern) = snapshot
                    .document()
                    .data()
                    .patterns
                    .iter()
                    .find(|p| p.id == id)
                else {
                    return Ok(None);
                };
                let start = SongTick::new(u64::from(column) * BAR.as_u64());
                let slot = Slot {
                    track: row.id,
                    start,
                };
                let length = TickSpan::new(pattern.length.as_u64());
                if !matches!(slot.occupancy(&snapshot, length), edit::Occupancy::Free) {
                    return Ok(None);
                }
                let mode = if self.copy.get()? {
                    Mode::Copy
                } else {
                    Mode::Link
                };
                let x = g.x(f64::from(column));
                let right = g.x(f64::from(column) + bars(length.as_u64()));
                let rect = Rect::new(x, y, (right - x).max(0.), g.height)?.intersection(g.body);
                Ok(Some((Target::Bar(slot, id, mode), rect)))
            }
            Item::Instrument(id) if (0.0..LEFT).contains(&at.x()) && row.instrument != Some(id) => {
                let gutter = Rect::new(0., g.body.y(), LEFT, g.body.height())?;
                Ok(Some((
                    Target::Header(row.id, id),
                    Rect::new(0., y, LEFT, g.height)?.intersection(gutter),
                )))
            }
            _ => Ok(None),
        }
    }

    fn commit_drop(&mut self, target: Target) -> Result<bool, RuntimeError> {
        match target {
            Target::Bar(slot, pattern, mode) => {
                let placed = edit::place(&mut self.owner.borrow_mut(), slot, pattern, mode);
                let id = match placed {
                    Ok(id) => id,
                    Err(error) => {
                        self.message.set(Message::error(error))?;
                        return Ok(false);
                    }
                };
                self.patterns.set(false)?;
                self.marked = BTreeSet::from([id]);
                self.clicks.reset();
                if !self.select_placement(id, Some(pattern), matches!(mode, Mode::Copy))? {
                    return Ok(false);
                }
                self.inspector.clip(id)?;
            }
            Target::Header(track, id) => {
                let ops =
                    bindings::instrumented(&self.owner.borrow().core.snapshot(), track, Some(id));
                let applied = self.owner.borrow_mut().apply_all(AtomicEdit::new(ops));
                if let Err(error) = applied {
                    self.message.set(Message::error(error))?;
                    return Ok(false);
                }
                self.inspector.track(&self.browser, track)?;
                let missing = self.missing(|clip| clip.track == track);
                self.message.set(if missing.is_empty() {
                    Message::info(format!(
                        "Track {} now uses instrument {}",
                        track.as_u64(),
                        id.as_u64()
                    ))
                } else {
                    missing
                })?;
            }
        }
        Ok(true)
    }

    pub(super) fn browser_drag(
        &mut self,
        cx: &mut EventContext,
        event: &DragEvent<'_>,
    ) -> Result<DropResponse, RuntimeError> {
        let Some(&payload) = event.payload().downcast_ref::<Transfer>() else {
            return Ok(DropResponse::Rejected);
        };
        let target = match (event.phase(), cx.to_local(event.position())) {
            (DragPhase::Leave, _) | (_, None) => None,
            (_, Some(at)) => self.target(at, payload)?,
        };
        let preview = match event.phase() {
            DragPhase::Drop | DragPhase::Leave => Preview::Idle,
            _ => target
                .as_ref()
                .map_or(Preview::Forbidden, |(_, rect)| Preview::Target(*rect)),
        };
        if self.drop_preview != preview {
            self.drop_preview = preview;
            cx.invalidate(Invalidation::Paint);
        }
        let Some((target, _)) = target else {
            return Ok(if event.phase() == DragPhase::Leave {
                DropResponse::Rejected
            } else {
                DropResponse::Forbidden
            });
        };
        let operation = if matches!(target, Target::Bar(_, _, Mode::Copy)) {
            DropOperation::Copy
        } else {
            DropOperation::Link
        };
        if event.phase() == DragPhase::Drop && !self.commit_drop(target)? {
            return Ok(DropResponse::Forbidden);
        }
        Ok(DropResponse::Accepted(operation))
    }
}
