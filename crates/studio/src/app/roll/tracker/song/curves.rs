//! Each visible pass projects one source lane. The captured grid stays in
//! source ticks, so moving a point updates every occurrence in one edit.
use super::*;
use crate::{
    app::curves::{Handle, RowLane},
    document::Error,
};
use perty_project::occurrence::PlacementPass;
use std::{collections::btree_map::Entry, rc::Rc};

#[derive(Default)]
pub(super) struct Interaction {
    pub drag: Option<(plot::Pull, RowLane)>,
    hover: Option<Point>,
    clicks: pert_ui::ClickCounter,
}

pub(super) struct Column {
    pub lane: Rc<RowLane>,
    pattern: Option<PatternId>,
}

impl Column {
    pub fn title(&self) -> String {
        let scope = self
            .pattern
            .map_or_else(|| "Track".into(), |id| format!("P{}", id.as_u64()));
        format!("{scope} · {}", self.lane.short)
    }
}

impl Plan {
    pub(super) fn add_curves(&mut self) -> Result<(), Error> {
        let mut patterns = BTreeMap::new();
        let last = crate::app::arrangement::tracks(&self.snapshot)
            .flat_map(|t| &t.automation)
            .filter_map(|l| l.points.last())
            .map(|p| p.at)
            .max();
        if let Some(last) = last {
            self.end = self.end.max(last);
        }
        let end = TickSpan::new(self.end.as_u64().max(phrase::BAR.as_u64()));
        let mut slots = Vec::new();
        for slot in &self.slots {
            slots.push(*slot);
            let Slot::Clips(group) = *slot else { continue };
            let g = &self.groups[group];
            let mut add = |lane, pattern| {
                slots.push(Slot::Curve(group, self.curves.len()));
                self.curves.push(Column { lane, pattern });
            };
            if g.lane == 0 {
                for lane in RowLane::track(&self.snapshot, g.track, end)? {
                    add(Rc::new(lane), None);
                }
            }
            let mut seen = BTreeSet::new();
            for clip in &g.clips {
                if !seen.insert(clip.pattern) {
                    continue;
                }
                let lanes = match patterns.entry(clip.pattern) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => e.insert(
                        RowLane::of(&self.snapshot, clip.pattern)?
                            .into_iter()
                            .map(Rc::new)
                            .collect::<Vec<_>>(),
                    ),
                };
                for lane in lanes.iter() {
                    add(lane.clone(), Some(clip.pattern));
                }
            }
        }
        self.slots = slots;
        // A final point can sit exactly on the boundary.
        if !self.curves.is_empty() {
            self.end = SongTick::new(end.as_u64().saturating_add(1));
        }
        Ok(())
    }
}

struct Piece {
    column: usize,
    grid: plot::Grid,
    end: TickSpan,
    x: f32,
}

impl Clip {
    fn curve_passes(
        &self,
        first: SongTick,
        last: SongTick,
        rows: usize,
        add: &mut impl FnMut(SongTick, TickSpan),
    ) {
        let pass_at = |tick: SongTick| {
            tick.as_u64().saturating_sub(self.start.as_u64()) / self.length.as_u64()
        };
        let begin = pass_at(first);
        let final_pass = pass_at(last);
        // Bound work even for imported patterns shorter than a pixel.
        let limit = begin.saturating_add((rows * plan::PASSES) as u64);
        for pass in begin..=final_pass.min(limit) {
            let Ok(binding) = self
                .placed
                .clock_binding(self.length, PlacementPass::new(pass))
            else {
                break;
            };
            let Ok(origin) = u64::try_from(binding.origin().as_i128()) else {
                continue;
            };
            if origin >= self.end.as_u64() {
                break;
            }
            let Ok(len) = u64::try_from(binding.local_end().get()) else {
                continue;
            };
            add(
                SongTick::new(origin),
                TickSpan::new(len.min(self.end.as_u64() - origin)),
            );
        }
    }
}

impl SongTracker {
    fn pieces(&self, plan: &Plan) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let rows = self.shown(plan);
        let step = plan.spacing.as_u64();
        let first = plan.tick(rows.start).as_u64();
        let last = plan.tick(rows.end);
        let start = first as f64 - step as f64 * 0.5;
        let stop = last.as_u64() as f64 - step as f64 * 0.5;
        let earliest = SongTick::new(first.saturating_sub(step));
        for (_, slot, x) in self.slots(plan) {
            let Slot::Curve(group, column) = slot else {
                continue;
            };
            let mut add = |origin: SongTick, end: TickSpan| {
                let origin = origin.as_u64() as f64;
                let from = (start - origin).max(0.);
                let to = (stop - origin).min(end.as_u64() as f64);
                let top =
                    self.origin(plan).y(TOP) + ((origin + from - start) / step as f64) as f32 * ROW;
                if let Some(grid) =
                    plot::Grid::song(x, self.width(slot), top, from, to, plan.spacing)
                {
                    pieces.push(Piece {
                        column,
                        grid,
                        end,
                        x,
                    });
                }
            };
            let Some(pattern) = plan.curves[column].pattern else {
                add(
                    SongTick::new(0),
                    TickSpan::new(plan.end.as_u64().saturating_sub(1)),
                );
                continue;
            };
            let clips = &plan.groups[group].clips;
            for clip in clips[clips.partition_point(|c| (c.end.as_u64() as f64) < start)..]
                .iter()
                .take_while(|c| c.start.as_u64() as f64 <= stop)
                .filter(|c| c.pattern == pattern)
            {
                clip.curve_passes(earliest, last, rows.len(), &mut add);
            }
        }
        pieces
    }

    pub(super) fn paint_curves(&self, p: &mut Painter, plan: &Plan) -> Result<(), DrawError> {
        let rows = self.shown(plan);
        for piece in self.pieces(plan) {
            let Piece {
                grid, column, x, ..
            } = piece;
            let source = &plan.curves[column].lane;
            let held = self
                .curves
                .drag
                .as_ref()
                .map(|(pull, _)| pull)
                .filter(|pull| pull.preview.id == source.id);
            let lane = held.map_or(source.as_ref(), |pull| &pull.preview);
            let hover = self.curves.hover.filter(|at| grid.contains(*at));
            grid.draw(p, lane, hover, held.map(|pull| pull.handle))?;
            let start = self.origin(plan).y(TOP);
            for i in grid.rows(start, rows.len()) {
                let y = start + i as f32 * ROW;
                let at = hover
                    .filter(|at| (y..y + ROW).contains(&at.y()))
                    .map_or(y + ROW * 0.5, |at| at.y());
                let tick = grid.tick(at);
                if grid.includes(tick)
                    && let Some(text) = lane.readout(tick)
                {
                    super::paint::left(
                        p,
                        x + 2.,
                        y,
                        plot::LABEL - 2.,
                        &text,
                        ColorRole::OnSurface,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn save_curve(&self, plan: &Plan, edit: Result<Option<Op>, Error>) -> Result<(), RuntimeError> {
        let result = edit.and_then(|op| {
            if self.owner.borrow().core.snapshot().revision() != plan.snapshot.revision() {
                return Err("Song changed. Try again".into());
            }
            if let Some(op) = op {
                self.owner.borrow_mut().apply(op)?;
            }
            Ok(())
        });
        self.message.set(Message::outcome(result))
    }

    pub(super) fn curve_pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        at: Point,
    ) -> Result<bool, RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(false);
        };
        if let Some((mut pull, source)) = self.curves.drag.take() {
            let release = event.kind() == PointerKind::Release(PointerButton::Primary);
            if matches!(event.kind(), PointerKind::Move) || release {
                pull.update(&source, at, cx.modifiers().shift)?;
            }
            if release {
                cx.release_pointer();
                self.save_curve(plan, source.finish(&pull.preview))?;
            } else {
                self.curves.drag = Some((pull, source));
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(true);
        }
        if plan.curves.is_empty() {
            return Ok(false);
        }
        let piece = self
            .pieces(plan)
            .into_iter()
            .rev()
            .filter(|piece| at.y() >= TOP && piece.grid.contains(at))
            .map(|piece| {
                let hit = piece.grid.hit(&plan.curves[piece.column].lane, at);
                (piece, hit)
            })
            // Two passes can meet at the pointer. Prefer a handle over empty space.
            .min_by_key(|(_, hit)| hit.is_none());
        let hover = piece
            .as_ref()
            .filter(|_| event.kind() != PointerKind::Leave && !event.is_outside())
            .map(|_| at);
        if self.curves.hover != hover {
            self.curves.hover = hover;
            cx.invalidate(Invalidation::Paint);
        }
        let PointerKind::Press(button) = event.kind() else {
            return Ok(false);
        };
        let Some((piece, hit)) = piece else {
            self.curves.clicks.reset();
            return Ok(false);
        };
        let Piece {
            grid, column, end, ..
        } = piece;
        let lane = plan.curves[column].lane.with_end(end);
        if button == PointerButton::Secondary {
            self.curves.clicks.reset();
            if let Some(Handle::Knot(index)) = hit {
                self.save_curve(plan, lane.remove_point(index))?;
            }
            return Ok(true);
        }
        if button != PointerButton::Primary {
            return Ok(false);
        }
        self.follow.set(false)?;
        cx.request_focus();
        if let Some(handle) = hit {
            self.curves.clicks.reset();
            cx.capture_pointer()?;
            self.curves.drag = Some((plot::Pull::begin(column, handle, grid, at, &lane), lane));
        } else if !cx.modifiers().shift && self.curves.clicks.press_event(cx, event) == Some(2) {
            self.curves.clicks.reset();
            self.save_curve(
                plan,
                lane.add_point(grid.tick(at.y()), plan.spacing, grid.level(at.x())),
            )?;
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }
}
