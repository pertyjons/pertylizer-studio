//! Draws, moves and resizes sections by whole bars. Release makes one edit.
use super::super::bars::{carried, time_at};
use super::*;
use crate::components::interval::{Geometry, Zone};

#[derive(Clone, Copy)]
pub(super) enum Gesture {
    /// From a free place.
    Create(SongTick),
    /// Moves a section by its body, or resizes it by an edge.
    Edit(SectionId, Zone),
}

/// Start and end, where the end is outside.
pub(in crate::app::arrangement) type Span = (SongTick, SongTick);

pub(in crate::app::arrangement) struct Drag {
    gesture: Gesture,
    pressed: Point,
    anchor: u64,
    target: u64,
    grid: Geometry,
    revision: ProjectRevision,
    pub(super) span: Result<Span, &'static str>,
}

/// Refuses a time that another section than `id` has a part of.
pub(super) fn check_space(
    sections: &[Section],
    id: SectionId,
    start: SongTick,
    end: SongTick,
) -> Result<(), &'static str> {
    let mut others = sections.iter().filter(|section| section.id != id);
    if others.any(|section| section.start < end && start < section.end()) {
        return Err("Another section is there");
    }
    Ok(())
}

/// `own` after a drag of a part of it from one bar to another.
pub(in crate::app::arrangement) fn reshaped(
    bars: &SongBars,
    own: Span,
    zone: Zone,
    anchor: u64,
    target: u64,
) -> Span {
    let (start, end) = own;
    match zone {
        Zone::Body => {
            let bar = (bars.at(start).index + target).saturating_sub(anchor);
            let to = carried(bars, start, bar).as_u64();
            let length = end.as_u64() - start.as_u64();
            (SongTick::new(to), SongTick::new(to.saturating_add(length)))
        }
        Zone::Start => {
            let last = bars.at(SongTick::new(end.as_u64() - 1)).index;
            (bars.bar(target.min(last)).start, end)
        }
        Zone::End => (start, bars.bar(target.max(bars.at(start).index)).end),
    }
}

/// What a drag from one bar to another makes. Drawing and resizing stop at the next
/// section.
pub(super) fn proposal(
    bars: &SongBars,
    sections: &[Section],
    gesture: Gesture,
    anchor: u64,
    target: u64,
) -> Result<Span, &'static str> {
    let bar = |index| bars.bar(index).start.as_u64();
    // The nearest sections around a place.
    let before = |at: u64| {
        let ends = sections.iter().map(|section| section.end().as_u64());
        ends.filter(|end| *end <= at).max().unwrap_or(0)
    };
    let after = |at: u64| {
        let starts = sections.iter().map(|section| section.start.as_u64());
        starts
            .filter(|start| *start >= at)
            .min()
            .unwrap_or(u64::MAX)
    };
    let (start, end) = match gesture {
        Gesture::Create(at) => {
            let at = at.as_u64();
            let (first, last) = (anchor.min(target), anchor.max(target));
            let start = bar(first).max(before(at));
            (start, bar(last + 1).min(after(at)))
        }
        Gesture::Edit(id, zone) => {
            let own = sections.iter().find(|section| section.id == id);
            let own = own.ok_or("Section removed")?;
            let own = (own.start, own.end());
            let (start, end) = reshaped(bars, own, zone, anchor, target);
            match zone {
                Zone::Body => {
                    check_space(sections, id, start, end)?;
                    (start.as_u64(), end.as_u64())
                }
                Zone::Start => {
                    let to = start.as_u64().max(before(own.0.as_u64()));
                    (to, end.as_u64())
                }
                Zone::End => {
                    let to = end.as_u64().min(after(own.1.as_u64()));
                    (start.as_u64(), to)
                }
            }
        }
    };
    Ok((SongTick::new(start), SongTick::new(end)))
}

/// The bar at `x`, or the nearest one in view.
pub(in crate::app::arrangement) fn bar_at(bars: &SongBars, g: Geometry, x: f32) -> u64 {
    let inside = x.clamp(g.body.x(), g.body.x() + g.body.width() - 0.01);
    bars.at(time_at(g, inside)).index
}

impl Timeline {
    /// The section in the strip at `at`, and the part of it. None beside the strip.
    fn section_at(&self, g: Geometry, at: Point) -> Option<Option<(SectionId, Zone)>> {
        let strip = (START..TOP).contains(&at.y());
        if !strip || at.x() < g.body.x() || at.x() >= g.body.x() + g.body.width() {
            return None;
        }
        Some(self.parts.iter().rev().find_map(|section| {
            let (start, end) = edges(section);
            (g.x(start) <= at.x() && at.x() < g.x(end))
                .then(|| (section.id, g.zone(at, start, end)))
        }))
    }

    pub(in crate::app::arrangement) fn section_cursor(&self, at: Point) -> Option<CursorIcon> {
        let (_, zone) = self.section_at(self.grid.get()?, at)??;
        Some(match zone {
            Zone::Body => CursorIcon::Move,
            Zone::Start | Zone::End => CursorIcon::ResizeHorizontal,
        })
    }

    /// A press in the strip, or none if it was elsewhere.
    pub(in crate::app::arrangement) fn section_press(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<Option<InputOutcome>, RuntimeError> {
        let PointerKind::Press(button) = event.kind() else {
            return Ok(None);
        };
        let at = cx
            .to_local(event.position())
            .filter(|_| !event.is_outside());
        let (Some(at), Some(g), Some(page)) = (at, self.grid.get(), &self.page) else {
            // Without a timeline there is no section that the menu could be for.
            return Ok((button == PointerButton::Secondary).then_some(InputOutcome::Handled));
        };
        let revision = page.revision;
        let found = self.section_at(g, at);
        if button == PointerButton::Secondary {
            // The menu around the timeline takes what is left to it.
            return Ok(Some(match found {
                Some(Some((id, _))) => {
                    self.inspector.section(id)?;
                    InputOutcome::Ignored
                }
                _ => InputOutcome::Handled,
            }));
        }
        let (PointerButton::Primary, Some(found)) = (button, found) else {
            return Ok(None);
        };
        cx.request_focus();
        let gesture = match found {
            Some((id, zone)) => {
                if self.clicks.press_event(cx, event) == Some(2) {
                    self.clicks.reset();
                    self.inspector.section(id)?;
                    self.sections.go_to()?;
                    return Ok(Some(InputOutcome::Handled));
                }
                Gesture::Edit(id, zone)
            }
            None => {
                self.clicks.reset();
                self.inspector.leave_mark()?;
                Gesture::Create(time_at(g, at.x()))
            }
        };
        cx.capture_pointer()?;
        let bar = bar_at(&self.bars, g, at.x());
        self.part_drag = Some(Drag {
            gesture,
            pressed: at,
            anchor: bar,
            target: bar,
            grid: g,
            revision,
            span: Err("Drag over the bars of the section"),
        });
        cx.invalidate(Invalidation::Paint);
        Ok(Some(InputOutcome::Handled))
    }

    /// Goes on with a drag that began in the strip. False without one.
    pub(in crate::app::arrangement) fn section_drag(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let Some(mut drag) = self.part_drag.take() else {
            return Ok(false);
        };
        let at = cx.to_local(event.position());
        if let Some(at) = at {
            let target = bar_at(&self.bars, drag.grid, at.x());
            // A new section can have a single bar, and an edge can lie inside one.
            let single = !matches!(drag.gesture, Gesture::Edit(_, Zone::Body))
                && drag.span.is_err()
                && at.distance(drag.pressed) >= pert_ui::DRAG_THRESHOLD;
            if target != drag.target || single {
                self.clicks.reset();
                drag.target = target;
                drag.span = proposal(&self.bars, &self.parts, drag.gesture, drag.anchor, target);
            }
        }
        if event.kind() == PointerKind::Release(PointerButton::Primary) {
            self.tip.finish(cx);
            cx.release_pointer();
            self.finish_section(&drag)?;
        } else {
            if let Some(at) = at
                && (drag.target != drag.anchor || drag.span.is_ok() || self.tip.is_visible())
            {
                self.tip.show(cx, at, self.describe(&drag))?;
            }
            self.part_drag = Some(drag);
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }

    fn describe(&self, drag: &Drag) -> String {
        let (start, end) = match drag.span {
            Ok(span) => span,
            Err(reason) => return format!("Cannot place the section\n{reason}"),
        };
        let action = match drag.gesture {
            Gesture::Create(_) => "New section",
            Gesture::Edit(_, Zone::Body) => "Move",
            Gesture::Edit(_, Zone::Start | Zone::End) => "Resize",
        };
        let length = end.as_u64().saturating_sub(start.as_u64());
        let time = interval(&self.bars, start, length);
        format!("{action}\n{time}")
    }

    fn finish_section(&self, drag: &Drag) -> Result<(), RuntimeError> {
        match drag.gesture {
            Gesture::Create(_) => {
                if drag.span.is_err() {
                    let text = "Drag over the bars of a new section";
                    return self.message.set(text.into());
                }
            }
            Gesture::Edit(id, _) => {
                // Not at the press, since Inspector can open then and move the timeline.
                self.inspector.section(id)?;
                // A click only chooses, and a drag back changes nothing.
                let own = self.parts.iter().find(|section| section.id == id);
                let same = own.is_some_and(|own| drag.span == Ok((own.start, own.end())));
                if same || (drag.target == drag.anchor && drag.span.is_err()) {
                    return Ok(());
                }
            }
        }
        let revision = self.owner.borrow().core.snapshot().revision();
        if self.grid.get() != Some(drag.grid) || revision != drag.revision {
            let text = "Timeline changed during drag";
            return self.message.set(Message::error(text));
        }
        let (start, end) = match drag.span {
            Ok(span) => span,
            Err(reason) => return self.message.set(Message::error(reason)),
        };
        match drag.gesture {
            Gesture::Create(_) => self.sections.create(start, end),
            Gesture::Edit(id, _) => {
                let marks = &self.sections.marks;
                marks.apply(|snapshot| placed(snapshot, id, start, end))?;
                Ok(())
            }
        }
    }
}
