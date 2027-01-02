//! Columns for the pattern's automation lanes, left of the voices.
use super::*;
use crate::components::status::Message;
use crate::{
    app::{
        curves::{self, Cell, RowLane},
        workspace::Navigation,
    },
    components::inspection::{number, object},
};
use pert_ui::InspectValue as Value;
use perty_project::identity::AutomationLaneId;

/// The width of a lane, with room for the head's longest name.
pub(super) const WIDTH: f32 = 192.;

/// Where a lane opens as a curve. Patterns has the panel, also for Arrangement.
pub(in crate::app::roll) struct Panel {
    pub nav: Navigation,
    pub tools: pert_ui::ToolWindowController,
    pub lane: Signal<Option<AutomationLaneId>>,
}

#[derive(Default)]
pub(super) struct Columns {
    pub lanes: Vec<RowLane>,
    /// The lane that the cursor is in, or none while it is in a voice.
    pub cursor: Option<AutomationLaneId>,
    read: Option<(ProjectRevision, PatternId)>,
    /// Plus or minus moved a point last, so another minus is not a sign.
    pub stepping: bool,
    /// What the status line says about the cursor's lane.
    pub told: Option<Message>,
    /// How many lanes the columns were last placed for.
    pub placed: usize,
    problem: Option<Message>,
}

impl Columns {
    /// Looking up the names goes through the song, so it waits for another revision.
    pub fn read(&mut self, bar: &Bar) {
        let wanted = (bar.source.revision(), bar.id);
        if self.read == Some(wanted) {
            return;
        }
        self.read = Some(wanted);
        self.lanes = match RowLane::of(&bar.source, bar.id) {
            Ok(lanes) => lanes,
            Err(error) => {
                self.problem = Some(Message::error(format!(
                    "Automation cannot be shown. {error}"
                )));
                Vec::new()
            }
        };
    }
}

impl Tracker {
    pub(super) fn lane_count(&self) -> usize {
        if self.column_mode != ColumnMode::Full {
            0
        } else {
            self.automation.lanes.len()
        }
    }

    /// The place of the cursor's lane, while the cursor is in one.
    pub(super) fn lane(&self) -> Option<usize> {
        let cursor = self
            .automation
            .cursor
            .filter(|_| self.column_mode == ColumnMode::Full)?;
        (self.automation.lanes.iter()).position(|lane| lane.id == cursor)
    }

    pub(super) fn slot_width(&self, slot: usize) -> f32 {
        match slot.checked_sub(self.lane_count()) {
            Some(voice) => self.voice_width(voice),
            None => WIDTH.min(self.available()),
        }
    }

    /// The columns in view, lanes first and then voices, with left edges and widths.
    pub(super) fn slots(&self) -> impl Iterator<Item = (usize, f32, f32)> + '_ {
        let end = GUTTER + self.available();
        (self.leftmost()..=self.lane_count() + self.max_voice()).scan(GUTTER, move |x, slot| {
            let w = self.slot_width(slot);
            let start = *x;
            *x += w;
            (*x <= end + 0.01).then_some((slot, start, w))
        })
    }

    pub(super) fn visible_lanes(&self) -> impl Iterator<Item = (usize, &RowLane, f32, f32)> + '_ {
        self.slots().map_while(|(slot, x, w)| {
            let lane = self.automation.lanes.get(slot);
            Some((slot, lane.filter(|_| slot < self.lane_count())?, x, w))
        })
    }

    /// Whether a row belongs to the edit of the cursor's lane.
    fn covers(&self, row: usize) -> bool {
        self.lane_rows().range.contains(&(row as u64))
    }

    /// The rows from where Shift was held to the cursor.
    pub(super) fn lane_rows(&self) -> curves::Rows {
        let row = |tick: ClipTick| tick.as_u64() / self.spacing.as_u64();
        let here = row(self.cursor);
        let from = self.origin.map_or(here, |(tick, _)| row(tick));
        curves::Rows {
            range: from.min(here)..=from.max(here),
            step: self.spacing,
        }
    }

    /// Puts the cursor back in the voices when the Tracker is not shown.
    pub(in crate::app::roll) fn drop_lane(&mut self) {
        if self.automation.cursor.take().is_some() {
            self.origin = None;
        }
    }

    /// Whether the status line has to change after the lanes were read.
    pub(in crate::app::roll) fn lane_news(&self) -> bool {
        self.automation.problem.is_some()
            || (self.automation.told.is_some() && self.lane().is_none())
    }
}

impl Roll {
    pub(in crate::app::roll) fn tell_lane_news(&mut self) -> Result<(), RuntimeError> {
        if self.tracker.lane().is_none()
            && let Some(told) = self.tracker.automation.told.take()
            && self.message.get()? == told
        {
            self.message.set(Message::default())?;
        }
        match self.tracker.automation.problem.take() {
            Some(problem) => self.message.set(problem),
            None => Ok(()),
        }
    }

    pub(super) fn paint_lane_names(&self, p: &mut Painter) -> Result<(), DrawError> {
        let t = &self.tracker;
        let here = t.lane();
        for (index, lane, x, w) in t.visible_lanes() {
            let role = if here == Some(index) {
                ColorRole::Primary
            } else {
                ColorRole::Muted
            };
            paint::right(p, x, 0., w, &lane.short, role)?;
        }
        Ok(())
    }

    /// Keep a separate strip for typed values and point labels.
    pub(super) fn paint_lane_row(
        &self,
        p: &mut Painter,
        bar: &Bar,
        row: usize,
        y: f32,
    ) -> Result<(), DrawError> {
        let t = &self.tracker;
        let here = t.lane();
        let cursor = (t.cursor.as_u64() / t.spacing.as_u64()) as usize;
        for (index, lane, x, w) in t.visible_lanes() {
            let slot = Rect::new(x, y, w, ROW)?;
            let marked = here == Some(index) && t.origin.is_some() && t.covers(row);
            if marked {
                p.fill_rect(slot, p.color(ColorRole::SelectionFocused));
            }
            p.fill_rect(Rect::new(x, y, 1., ROW)?, p.color(ColorRole::Outline));
            let lane = t.plotted(index, lane);
            let (label, hover) = t.label(bar, x, w, y);
            let (mut text, mut role) = match lane.cell(row as u64, t.spacing) {
                Cell::Between(text) if here == Some(index) && row == cursor => {
                    (text, ColorRole::Muted)
                }
                Cell::Blank | Cell::Between(_) => (String::new(), ColorRole::Muted),
                Cell::Point(text, _) => (text, ColorRole::OnSurface),
                Cell::Points(count) => (format!("{count} points"), ColorRole::Warning),
            };
            if role == ColorRole::Muted
                && let Some(value) = hover.and_then(|tick| lane.readout(tick))
            {
                text = value;
                role = ColorRole::Primary;
            }
            if here == Some(index) && row == cursor {
                let accent = p.color(ColorRole::Primary);
                p.draw_shape(
                    slot,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(accent.scale_alpha(0.18)?)
                        .with_border(Length::from(1), accent),
                )?;
                if !t.digits.is_empty() {
                    text.clone_from(&t.digits);
                    role = if marked {
                        ColorRole::OnSurface
                    } else {
                        ColorRole::Primary
                    };
                }
            }
            if !text.is_empty() {
                paint::right(p, x, y, label, &text, role)?;
            }
        }
        Ok(())
    }

    /// Points as marks in the overview, whose columns are `width` wide.
    pub(super) fn paint_lane_map(
        &self,
        p: &mut Painter,
        area: Rect,
        width: f32,
        bar: &Bar,
    ) -> Result<(), DrawError> {
        let t = &self.tracker;
        let color = p.color(ColorRole::Info);
        for (index, lane) in t.automation.lanes.iter().take(t.lane_count()).enumerate() {
            let x = area.x() + (index as f32 + 0.12) * width;
            for at in lane.times() {
                let down = (at as f64 / bar.length.as_u64() as f64) as f32;
                let y = area.y() + area.height() * down;
                p.fill_rect(Rect::new(x, y, (width * 0.76).max(1.), 1.5)?, color);
            }
        }
        Ok(())
    }

    /// Visible lanes with their left edges and what their visible rows have.
    pub(super) fn inspect_lanes(&self, top: usize, rows: usize) -> Value {
        let t = &self.tracker;
        let lanes = t.visible_lanes().map(|(index, lane, x, width)| {
            let cells = (top..top + rows).filter_map(|row| {
                let mut cell = vec![("row", number(row))];
                match lane.cell(row as u64, t.spacing) {
                    Cell::Blank => return None,
                    Cell::Between(text) => cell.push(("between", Value::Text(text))),
                    Cell::Point(text, after) => {
                        cell.push(("point", Value::Text(text)));
                        cell.push(("offset", number(after.as_u64())));
                    }
                    Cell::Points(count) => cell.push(("points", number(count))),
                }
                Some(Value::Object(
                    (cell.into_iter())
                        .map(|(name, value)| (name.to_owned(), value))
                        .collect(),
                ))
            });
            object([
                ("lane", number(index + 1)),
                ("name", Value::Text(lane.name.clone())),
                ("head", Value::Text(lane.short.clone())),
                ("x", Value::from(x)),
                ("width", Value::from(width)),
                ("cells", Value::List(cells.collect())),
            ])
        });
        Value::List(lanes.collect())
    }
}
