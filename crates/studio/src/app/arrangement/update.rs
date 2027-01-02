//! Follows the document, zoom and selection.
use super::*;
use crate::components::interval::FollowAnchor;

impl Timeline {
    pub(super) fn follow_inputs(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let selected = cx.read(&self.selected)?;
        if let Some(id) = cx.read(&self.browser.jump.read_only())? {
            self.jump.set(Some(id));
            self.marked = BTreeSet::from([id]);
            cx.notifier().request();
            cx.request_layout();
        }
        self.chosen = cx.read_paint(&self.browser.track())?;
        self.part = cx.read_paint(&self.chosen_part)?;
        if self.meter.follow(cx)? | self.tempo.follow(cx)? {
            self.input_reset();
            cx.cancel_input();
            cx.request_layout();
        }
        let start = cx.read(&self.start)?;
        self.playhead = cx
            .read_paint(&self.position)?
            .map(|t| TickSpan::new(t.as_u64()));
        let follow = cx.read_paint(&self.follow.read_only())?;
        let patterns = cx.read_paint(&self.patterns.read_only())?;
        if let Some(at) = self.playhead
            && self.jump.get().is_none()
            && !self.grid.panning()
            && self.drag.is_none()
            && self.part_drag.is_none()
            && self.loop_drag.is_none()
            && !self.meter.dragging()
            && !self.tempo.dragging()
            && self.drop_preview == drop::Preview::Idle
        {
            if follow && cx.motion() != pert_ui::MotionPreference::Reduced {
                self.grid.follow(column(at.as_u64()), FollowAnchor::Song)?;
            }
            if patterns
                && let Some(previous) = selected
                && let Some(page) = &self.page
                && let Some(row) = self
                    .rows
                    .iter()
                    .find(|row| row.cells.iter().any(|c| Some(c.placement.id) == selected))
                && let Some(c) = row.cells.iter().find(|c| c.active(at))
                && Some(c.placement.id) != selected
            {
                // Coalesce duplicate position reports. The next playhead update retries a full mailbox.
                match self.follow_clip.sender().send((
                    previous,
                    c.placement.id,
                    c.placement.pattern,
                    page.revision,
                )) {
                    Ok(()) | Err(pert_ui::SendError::Full(_)) => {}
                    // The timeline owns the mailbox. Once the runtime shuts down,
                    // there is no editor left to follow the playhead.
                    Err(pert_ui::SendError::Closed(_)) => {}
                }
            }
        }
        if let Some(track) = cx.read(&self.reveal_track.read_only())? {
            let snapshot = self.owner.borrow().core.snapshot();
            if let Some(row) = edit::tracks(&snapshot).position(|t| t.id == track) {
                self.row.set(Some(row));
                cx.request_layout();
            }
            cx.notifier().request();
        }
        if let Some(id) = cx.read(&self.sections.reveal.read_only())? {
            let snapshot = self.owner.borrow().core.snapshot();
            if let Ok(section) = sections::find(&snapshot, id) {
                (self.reveal_part).set(Some(column(section.start.as_u64())));
                cx.request_layout();
            }
            cx.notifier().request();
        }
        let offset = cx.read(&self.offset)?;
        // Playhead updates leave clip geometry, selection and note previews intact.
        let page = Page {
            revision: cx.read(&self.browser.revision())?,
            selected,
            start,
            offset,
        };
        if self.page.as_ref() == Some(&page) {
            return Ok(());
        }
        if let Some(old) = &self.page {
            if old.start != start {
                self.grid
                    .jump((f64::from(start) - f64::from(old.start)) * f64::from(COLUMNS))?;
            }
            if old.offset != offset {
                self.row.set(Some(offset));
            }
            if old.start != start || old.offset != offset || old.revision != page.revision {
                self.input_reset();
                cx.cancel_input();
            }
        }
        cx.request_layout();
        if self.page.as_ref().and_then(|p| p.selected) != selected
            && !selected.is_some_and(|id| self.marked.contains(&id))
        {
            self.marked = selected.into_iter().collect();
        }
        self.page = Some(page);
        let snapshot = self.owner.borrow().core.snapshot();
        self.rows.clear();
        let data = snapshot.document().data();
        self.parts.clone_from(&data.transport.sections);
        self.around = data.transport.loop_region;
        self.tempo.points = data.transport.tempo_points();
        self.meter.points = data.transport.meter_points();
        self.bars = data.transport.bars();
        self.marked
            .retain(|id| data.placements.iter().any(|p| p.id() == *id));
        let mut refs = BTreeMap::new();
        let mut by_track = BTreeMap::new();
        self.columns = 16;
        self.out_of_range = false;
        let sections = self.parts.iter().map(Section::end);
        let tempos = self.tempo.points.iter().map(|point| point.at);
        let meters = self.meter.points.iter().map(|point| point.at);
        let around = self.around.iter().map(|around| around.end);
        for end in sections.chain(tempos).chain(meters).chain(around) {
            match u32::try_from(end.as_u64().div_ceil(BAR.as_u64())) {
                Ok(last) => self.columns = self.columns.max(last.saturating_add(12)),
                Err(_) => self.out_of_range = true,
            }
        }
        for placement in &data.placements {
            if let Placement::Pattern(p) = placement {
                *refs.entry(p.pattern).or_insert(0usize) += 1;
                by_track.entry(p.track).or_insert_with(Vec::new).push(p);
            }
        }
        let patterns: BTreeMap<_, _> = data.patterns.iter().map(|p| (p.id, p)).collect();
        let mut previews = BTreeMap::new();
        for t in edit::tracks(&snapshot) {
            let mut cells = Vec::new();
            for p in by_track.remove(&t.id).unwrap_or_default() {
                let Some(pattern) = patterns.get(&p.pattern) else {
                    continue;
                };
                let length = p
                    .length_override
                    .unwrap_or(TickSpan::new(pattern.length.as_u64()));
                let end = p
                    .start
                    .as_u64()
                    .saturating_add(length.as_u64())
                    .div_ceil(BAR.as_u64());
                let Ok(last) = u32::try_from(end) else {
                    self.out_of_range = true;
                    continue;
                };
                self.columns = self.columns.max(last.saturating_add(12));
                let bar = previews
                    .entry(p.pattern)
                    .or_insert_with(|| Bar::grid(&snapshot, p.pattern).ok().map(std::rc::Rc::new))
                    .clone();
                cells.push(Clip {
                    placement: p.clone(),
                    name: pattern.name.clone(),
                    length,
                    bar,
                    shared: refs.get(&p.pattern).is_some_and(|n| *n > 1),
                });
            }
            cells.sort_by_key(|c| c.placement.start);
            let [r, g, b, _] = t.metadata.color.as_rgba();
            self.rows.push(RowData {
                instrument: t.instrument,
                id: t.id,
                mix: t.mix.clone(),
                name: edit::track_name(&snapshot, t),
                color: Color::from_srgb8(r, g, b, 255),
                cells,
            });
        }
        Ok(())
    }
}
