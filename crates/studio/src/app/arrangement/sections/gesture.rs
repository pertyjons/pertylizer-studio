//! Draws, moves and resizes sections by whole bars. Release makes one edit.
use super::*;
use crate::components::interval::{Geometry, HEADER, Zone};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gesture {
    /// From a free place.
    Create(SongTick),
    Move(SectionId),
    Start(SectionId),
    End(SectionId),
}

/// Start and end, where the end is outside.
pub(super) type Span = (SongTick, SongTick);

pub(in crate::app::arrangement) struct Drag {
    gesture: Gesture,
    pressed: Point,
    anchor: u32,
    target: u32,
    grid: Geometry,
    revision: ProjectRevision,
    pub(super) span: Result<Span, &'static str>,
}

/// Whether another section than `except` has a part of this time.
pub(super) fn taken(
    sections: &[Section],
    except: Option<SectionId>,
    start: SongTick,
    end: SongTick,
) -> bool {
    (sections.iter())
        .filter(|section| Some(section.id) != except)
        .any(|section| section.start < end && start < section.end())
}

/// What a drag from one bar to another makes. Drawing and resizing stop at the next
/// section.
pub(super) fn proposal(
    sections: &[Section],
    gesture: Gesture,
    anchor: u32,
    target: u32,
) -> Result<Span, &'static str> {
    let bar = BAR.as_u64();
    let [anchor, target] = [anchor, target].map(u64::from);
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
    let own = |id| -> Result<(u64, u64), &'static str> {
        let found = sections.iter().find(|section| section.id == id);
        let found = found.ok_or("Section removed")?;
        Ok((found.start.as_u64(), found.end().as_u64()))
    };
    let (start, end) = match gesture {
        Gesture::Create(at) => {
            let at = at.as_u64();
            let (first, last) = (anchor.min(target), anchor.max(target));
            let start = (first * bar).max(before(at));
            (start, ((last + 1) * bar).min(after(at)))
        }
        Gesture::Move(id) => {
            let (start, end) = own(id)?;
            let to = if target >= anchor {
                start.saturating_add((target - anchor) * bar)
            } else {
                start.saturating_sub((anchor - target) * bar)
            };
            let end = to.saturating_add(end - start);
            if taken(sections, Some(id), SongTick::new(to), SongTick::new(end)) {
                return Err("Another section is there");
            }
            (to, end)
        }
        Gesture::Start(id) => {
            let (start, end) = own(id)?;
            let to = target.min((end - 1) / bar) * bar;
            (to.max(before(start)), end)
        }
        Gesture::End(id) => {
            let (start, end) = own(id)?;
            let to = (target.max(start / bar) + 1) * bar;
            (start, to.min(after(end)))
        }
    };
    Ok((SongTick::new(start), SongTick::new(end)))
}

/// The bar at `x`, or the nearest one in view.
fn bar_at(g: Geometry, x: f32) -> u32 {
    let inside = x.clamp(g.body.x(), g.body.x() + g.body.width() - 0.01);
    // The grid has at most u32::MAX columns.
    g.column(inside).floor() as u32
}

impl Timeline {
    /// The section in the strip at `at`, and the part of it. None beside the strip.
    fn section_at(&self, g: Geometry, at: Point) -> Option<Option<(&Section, Zone)>> {
        let strip = (HEADER..TOP).contains(&at.y());
        if !strip || at.x() < g.body.x() || at.x() >= g.body.x() + g.body.width() {
            return None;
        }
        let edges = |section: &Section| {
            let (start, end) = (section.start.as_u64(), section.end().as_u64());
            (bars(start), bars(end))
        };
        let mut drawn = self.parts.iter().rev();
        let found = drawn.find(|section| {
            let (left, right) = edges(section);
            g.x(left) <= at.x() && at.x() < g.x(right)
        });
        Some(found.map(|section| {
            let (left, right) = edges(section);
            (section, g.zone(at, left, right))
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
        let found = found.map(|found| found.map(|(section, zone)| (section.id, zone)));
        if button == PointerButton::Secondary {
            // The menu around the timeline takes what is left to it.
            return Ok(Some(match found {
                Some(Some((id, _))) => {
                    self.sections.inspector.section(id)?;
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
                    self.sections.inspector.section(id)?;
                    self.sections.go_to()?;
                    return Ok(Some(InputOutcome::Handled));
                }
                match zone {
                    Zone::Start => Gesture::Start(id),
                    Zone::Body => Gesture::Move(id),
                    Zone::End => Gesture::End(id),
                }
            }
            None => {
                self.clicks.reset();
                self.sections.inspector.leave_section()?;
                let tick = (g.column(at.x()) * BAR.as_u64() as f64).floor() as u64;
                Gesture::Create(SongTick::new(tick))
            }
        };
        cx.capture_pointer()?;
        let bar = bar_at(g, at.x());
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
            let target = bar_at(drag.grid, at.x());
            // A new section can have a single bar.
            let single = matches!(drag.gesture, Gesture::Create(_))
                && drag.span.is_err()
                && at.distance(drag.pressed) >= pert_ui::DRAG_THRESHOLD;
            if target != drag.target || single {
                self.clicks.reset();
                drag.target = target;
                drag.span = proposal(&self.parts, drag.gesture, drag.anchor, target);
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
            Gesture::Move(_) => "Move",
            Gesture::Start(_) | Gesture::End(_) => "Resize",
        };
        let length = end.as_u64().saturating_sub(start.as_u64());
        let [start, length] = [start.as_u64(), length].map(TickSpan::new);
        let time = crate::app::phrase::interval_label(start, length);
        format!("{action}\n{time}")
    }

    fn finish_section(&self, drag: &Drag) -> Result<(), RuntimeError> {
        // Not at the press, since Inspector can open then and move the timeline.
        if let Gesture::Move(id) | Gesture::Start(id) | Gesture::End(id) = drag.gesture {
            self.sections.inspector.section(id)?;
        }
        // A click only chooses.
        if let Gesture::Create(_) = drag.gesture {
            if drag.span.is_err() {
                let text = "Drag over the bars of a new section";
                return self.message.set(text.into());
            }
        } else if drag.target == drag.anchor {
            return Ok(());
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
            Gesture::Move(id) | Gesture::Start(id) | Gesture::End(id) => {
                let sections = &self.sections;
                sections.apply(|snapshot| placed(snapshot, id, start, end))?;
                Ok(())
            }
        }
    }
}
