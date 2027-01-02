//! Where the rows and columns are, and which of them the cursor is in.
use super::*;

impl SongTracker {
    pub(super) fn compact(&self) -> bool {
        self.seen
            .as_ref()
            .is_some_and(|seen| seen.column_mode == ColumnMode::Compact)
    }

    pub(super) fn hex(&self) -> bool {
        self.seen.as_ref().is_none_or(|seen| seen.hex)
    }

    pub(super) fn fields(&self, slot: Slot) -> usize {
        match slot {
            Slot::Voice(..) if !self.compact() => FIELDS,
            _ => 1,
        }
    }

    pub(super) fn available(&self) -> f32 {
        self.size.get().map_or(VOICE, |(size, bar)| {
            (size.width() - GUTTER - bar.lane()).max(1.)
        })
    }

    pub(super) fn width(&self, slot: Slot) -> f32 {
        let width = match slot {
            Slot::Clips(_) => CLIPS,
            Slot::Curve(..) => automation::WIDTH,
            Slot::Voice(..) if self.compact() => 62.,
            Slot::Voice(..) => VOICE,
        };
        width.min(self.available())
    }

    /// Where a field of a voice starts, and how wide it is.
    pub(super) fn field_box(&self, slot: Slot, field: usize) -> (f32, f32) {
        let width = self.width(slot);
        if self.fields(slot) == 1 {
            return (0., width);
        }
        let edge = |field: usize| {
            (super::super::paint::OFFSETS.get(field))
                .map_or(width, |offset| offset * (width / VOICE))
        };
        (edge(field), edge(field + 1) - edge(field))
    }

    pub(super) fn body_height(&self, plan: &Plan) -> f32 {
        self.size.get().map_or(0., |(size, metrics)| {
            let bottom = if self.max_left(plan) > 0 {
                metrics.lane()
            } else {
                0.
            };
            (size.height() - TOP - bottom).max(0.)
        })
    }

    pub(super) fn rows(&self, plan: &Plan) -> usize {
        ((self.body_height(plan) / ROW) as usize).max(1)
    }

    pub(super) fn origin(&self, plan: &Plan) -> Scroll {
        self.scroll.limited(
            plan.count().saturating_sub(self.rows(plan)),
            self.max_left(plan),
        )
    }

    pub(super) fn top(&self, plan: &Plan) -> usize {
        self.origin(plan).first()
    }

    pub(super) fn shown(&self, plan: &Plan) -> std::ops::Range<usize> {
        self.origin(plan)
            .shown(self.body_height(plan), plan.count())
    }

    /// The first column in view, so that the one before `end` is whole.
    pub(super) fn aligned_left(&self, plan: &Plan, end: usize) -> usize {
        let mut room = self.available();
        let count = (plan.slots.get(..end).unwrap_or_default().iter().rev())
            .take_while(|slot| {
                room -= self.width(**slot);
                room >= -0.01
            })
            .count();
        end.saturating_sub(count.max(1))
    }

    fn max_left(&self, plan: &Plan) -> usize {
        self.aligned_left(plan, plan.slots.len())
    }

    pub(super) fn leftmost(&self, plan: &Plan) -> usize {
        self.scroll.left.min(self.max_left(plan))
    }

    /// The columns in view, with their left edges.
    pub(super) fn slots<'a>(
        &'a self,
        plan: &'a Plan,
    ) -> impl Iterator<Item = (usize, Slot, f32)> + 'a {
        let end = GUTTER + self.available() + 0.01;
        let slots = plan.slots.iter().copied().enumerate();
        slots
            .skip(self.leftmost(plan))
            .scan(GUTTER, move |x, (index, slot)| {
                let start = *x;
                *x += self.width(slot);
                (*x <= end).then_some((index, slot, start))
            })
    }

    pub(super) fn place_of(plan: &Plan, slot: Slot) -> Option<Place> {
        let (group, voice) = match slot {
            Slot::Clips(group) | Slot::Curve(group, _) => (group, None),
            Slot::Voice(group, voice) => (group, Some(voice)),
        };
        let group = plan.groups.get(group)?;
        Some(Place {
            track: group.track,
            lane: group.lane,
            voice,
            curve: match slot {
                Slot::Curve(_, index) => Some(plan.curves.get(index)?.lane.id),
                _ => None,
            },
        })
    }

    /// The column with the cursor, or the first one if it is gone.
    pub(super) fn slot(&self, plan: &Plan) -> usize {
        let at =
            |place| (plan.slots.iter()).position(|slot| Self::place_of(plan, *slot) == Some(place));
        self.place.and_then(at).unwrap_or(0)
    }

    /// The column that takes over when the cursor's own is gone: the last voice left in the
    /// same group, then the first group of the track, then what is there now.
    pub(super) fn next_slot(&self, plan: &Plan, before: usize) -> usize {
        let Some(gone) = self.place else {
            return 0;
        };
        let find = |lane: Option<usize>| {
            plan.slots.iter().rposition(|slot| {
                Self::place_of(plan, *slot).is_some_and(|place| {
                    place.track == gone.track
                        && lane.map_or(place.lane == 0 && place.voice.is_none(), |lane| {
                            place.lane == lane
                        })
                })
            })
        };
        (find(Some(gone.lane)).or_else(|| find(None)))
            .unwrap_or(before.min(plan.slots.len().saturating_sub(1)))
    }

    pub(super) fn reveal(&mut self) {
        let Some(plan) = self.plan.take() else {
            return;
        };
        let (row, slot) = (plan.row(self.cursor), self.slot(&plan));
        self.scroll = self.origin(&plan);
        self.scroll.reveal(row, self.rows(&plan));
        self.scroll.left = self
            .leftmost(&plan)
            .clamp(self.aligned_left(&plan, slot + 1), slot);
        self.plan = Some(plan);
    }

    /// The clip that is heard where the cursor is.
    pub(super) fn clip<'a>(&self, plan: &'a Plan) -> Option<&'a Clip> {
        let (Slot::Clips(group) | Slot::Curve(group, _) | Slot::Voice(group, _)) =
            *plan.slots.get(self.slot(plan))?;
        plan.clip(group, plan.row(self.cursor))
    }

    pub(super) fn scrollbars(&self, plan: &Plan) -> Result<Bars, pert_ui::GeometryError> {
        let Some((size, metrics)) = self.size.get() else {
            return Ok(Bars::default());
        };
        Bars::new(
            size,
            metrics,
            TOP,
            self.origin(plan),
            plan.count().saturating_sub(self.rows(plan)),
            plan.slots.len(),
            self.max_left(plan),
        )
    }

    /// Finds the cursor's column in another plan. False if it is somewhere else now.
    pub(super) fn keep(&mut self, plan: &Plan, before: usize) -> bool {
        let there = |slot: &Slot| Self::place_of(plan, *slot);
        let same = |place: Option<Place>| place.is_some() && place == self.place;
        if plan.slots.iter().any(|slot| same(there(slot))) {
            return plan.slots.get(before).is_some_and(|slot| same(there(slot)));
        }
        let next = self.next_slot(plan, before);
        self.place = plan.slots.get(next).and_then(there);
        false
    }

    /// Goes to the voice that the note has now, in the same row and group.
    pub(super) fn follow_note(&mut self, note: Option<(PatternId, NoteId)>) {
        let (Some(note), Some(plan)) = (note, &self.plan) else {
            return;
        };
        let Some(Slot::Voice(group, _)) = plan.slots.get(self.slot(plan)).copied() else {
            return;
        };
        let slots = plan.slots.iter().copied();
        let slots = slots.filter(|slot| matches!(slot, Slot::Voice(g, _) if *g == group));
        let window = plan.window(plan.row(self.cursor), 1, slots);
        let found = window.cells.iter().find(|(_, cell)| {
            let mut cell = cell.iter();
            cell.any(|hit| (hit.pattern, hit.note) == note)
        });
        if let Some(((_, group, voice), _)) = found {
            let place = Self::place_of(plan, Slot::Voice(*group, *voice));
            if place != self.place {
                self.place = place;
                self.reveal();
            }
        }
    }

    /// Keeps the cursor on a row and in a column that there are.
    pub(super) fn settle(&mut self) {
        let Some(plan) = &self.plan else {
            return;
        };
        // A step shorter than a row leaves the cursor inside it.
        let last = plan.tick(plan.count() - 1);
        if plan.row(self.cursor) >= plan.count() {
            self.cursor = last;
        }
        let slot = self.slot(plan);
        self.place = (plan.slots.get(slot)).and_then(|slot| Self::place_of(plan, *slot));
        let fields = plan.slots.get(slot).map_or(1, |slot| self.fields(*slot));
        self.field = self.field.min(fields - 1);
        self.scroll = self.origin(plan);
    }
}
