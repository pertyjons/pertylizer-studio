//! A vertical viewport over the same editor. The index points into one revision of the shared projection.
mod automation;
mod cells;
mod commands;
mod copied;
mod entry;
mod scroll;
mod settings;
mod song;
mod voices;
use super::*;
use perty_project::editor::VoiceLaneIndex;
use scroll::{Bars, Scroll, Thumb};
pub(super) use settings::{ColumnMode, Settings, rows};
pub(super) use song::{SongTracker, Switch};
use std::collections::BTreeMap;
use voices::Voices;
mod input;
mod inspect;
mod navigation;
mod paint;
mod plot;
mod take;
pub(super) use automation::Panel as LanePanel;
pub(super) use take::TakeCells;
pub(super) use voices::{entered, kept};

const ROW: f32 = 23.;
const GUTTER: f32 = 76.;
const VOICE: f32 = 286.;
/// The columns of a voice that is not folded, and the last of them.
const FIELDS: usize = 5;
const COMMAND: usize = 4;

fn anchor(tick: ClipTick, spacing: TickSpan) -> ClipTick {
    ClipTick::new(tick.as_u64() / spacing.as_u64() * spacing.as_u64())
}

/// Native levels are finite and normalized, so equality is reflexive.
#[derive(Clone, Copy, PartialEq)]
struct Level(NoteVelocity);
impl Eq for Level {}

pub(super) struct Tracker {
    pub enabled: bool,
    spacing: TickSpan,
    lanes: Voices,
    automation: automation::Columns,
    plot: plot::Interaction,
    cursor: ClipTick,
    voice: usize,
    field: usize,
    // Viewport columns, independent of the identities of notes currently displayed.
    folded: BTreeSet<usize>,
    origin: Option<(ClipTick, usize)>,
    scroll: Scroll,
    rows: std::cell::Cell<usize>,
    columns: std::cell::Cell<usize>,
    width: std::cell::Cell<f32>,
    column_mode: ColumnMode,
    pub hex: bool,
    pub show_map: bool,
    nav: navigation::Navigation,
    digits: String,
    /// The command that was last chosen or typed.
    chosen: Option<commands::Code>,
    pub(super) pending: Option<input::Chord>,
}
impl Default for Tracker {
    fn default() -> Self {
        Self {
            enabled: false,
            spacing: STEP,
            lanes: Voices::default(),
            automation: automation::Columns::default(),
            plot: plot::Interaction::default(),
            cursor: ClipTick::new(0),
            voice: 0,
            field: 0,
            folded: BTreeSet::new(),
            origin: None,
            scroll: Scroll::default(),
            rows: std::cell::Cell::new(1),
            columns: std::cell::Cell::new(1),
            width: std::cell::Cell::new(VOICE),
            column_mode: ColumnMode::Full,
            hex: true,
            show_map: true,
            nav: navigation::Navigation::default(),
            digits: String::new(),
            chosen: None,
            pending: None,
        }
    }
}
impl Tracker {
    pub fn cancel(&mut self) {
        self.plot = plot::Interaction::default();
        self.pending = None;
        self.origin = None;
        self.cancel_navigation();
        self.digits.clear();
    }
    pub fn update_scroll(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.scroll.update(cx)
    }
    pub fn follow(&mut self, at: ClipTick) {
        self.scroll
            .follow(at.as_u64(), self.spacing, self.rows.get());
    }
    // Layout can grow without an input event. Always use the visible origin
    // for drawing, hit testing and the next scroll gesture.
    fn origin(&self, bar: &Bar) -> Scroll {
        self.scroll.limited(self.last_top(bar), self.max_left())
    }
    fn top(&self, bar: &Bar) -> usize {
        self.origin(bar).first()
    }
    fn shown(&self, bar: &Bar) -> std::ops::Range<usize> {
        let height = self
            .nav
            .size
            .get()
            .map_or(self.rows.get() as f32 * ROW, |size| self.body_height(size));
        self.origin(bar).shown(height, self.count(bar))
    }
    fn extent(&self) -> usize {
        self.lanes
            .columns
            .len()
            .max(self.voice + 1)
            .max(self.columns.get())
            + self.lane_count()
    }
    fn available(&self) -> f32 {
        self.nav.size.get().map_or_else(
            || self.width.get() * self.columns.get() as f32,
            |size| (size.width() - GUTTER - self.nav.metrics.get().lane()).max(1.),
        )
    }
    // Count backwards so folding an earlier voice never pushes a visible
    // target off screen or leaves a blank strip at the right scroll limit.
    // The overview must not cover it either.
    fn aligned_left(&self, end: usize) -> usize {
        let mut room = self.available() - self.map_cover();
        let count = (0..end)
            .rev()
            .take_while(|&slot| {
                room -= self.slot_width(slot);
                room >= -0.01
            })
            .count();
        end.saturating_sub(count.max(1))
    }
    fn max_left(&self) -> usize {
        self.aligned_left(self.extent())
    }
    fn leftmost(&self) -> usize {
        self.scroll.left.min(self.max_left())
    }
    fn compact_voice(&self, voice: usize) -> bool {
        self.column_mode == ColumnMode::Compact || self.folded.contains(&voice)
    }
    fn voice_width(&self, voice: usize) -> f32 {
        if self.compact_voice(voice) {
            self.width.get().min(62.)
        } else {
            self.width.get()
        }
    }
    /// The voices in view, with their left edges and widths.
    fn visible(&self) -> impl Iterator<Item = (usize, f32, f32)> + '_ {
        (self.slots()).filter_map(|(slot, x, w)| Some((slot.checked_sub(self.lane_count())?, x, w)))
    }
    fn field_x(&self, voice: usize, field: usize) -> f32 {
        if field == 0 {
            return 0.;
        }
        if self.compact_voice(voice) || field >= paint::OFFSETS.len() {
            self.voice_width(voice)
        } else {
            paint::OFFSETS[field] * (self.width.get() / VOICE)
        }
    }
    pub fn resize(&self, size: Size, metrics: pert_ui::ScrollbarMetrics) {
        self.nav.size.set(Some(size));
        self.nav.metrics.set(metrics);
        let width = (size.width() - GUTTER - metrics.lane()).max(1.);
        self.width.set(if self.column_mode == ColumnMode::Compact {
            62_f32.min(width)
        } else {
            VOICE.min(width)
        });
        self.columns
            .set(((width / self.width.get()) as usize).max(1));
        self.rows
            .set(((self.body_height(size) / ROW) as usize).max(1));
    }

    // Only the last page needs room for a point at the pattern end.
    fn last_top(&self, bar: &Bar) -> usize {
        let rows = if self.lane_count() > 0
            && let Some(size) = self.nav.size.get()
        {
            (((self.body_height(size) - plot::END_MARGIN) / ROW) as usize).max(1)
        } else {
            self.rows.get()
        };
        self.count(bar).saturating_sub(rows)
    }

    fn reveal(&mut self) {
        let row = (self.cursor.as_u64() / self.spacing.as_u64()) as usize;
        self.scroll.reveal(row, self.rows.get());
        self.reveal_column();
    }
    /// Scrolls sideways to the cursor. The overview does not cover it if there is room.
    pub fn reveal_column(&mut self) {
        let slot = self.lane().unwrap_or(self.lane_count() + self.voice);
        self.scroll.left = self.leftmost().clamp(self.aligned_left(slot + 1), slot);
    }
    pub fn select(&mut self, bar: &Bar, marked: &BTreeSet<NoteId>) {
        self.origin = None;
        self.digits.clear();
        if let Some((tick, v)) = marked
            .iter()
            .find_map(|&id| self.lanes.locate(bar, id, self.spacing))
        {
            self.cursor = tick;
            self.voice = v;
            self.automation.cursor = None;
        }
        self.reveal();
    }
    fn count(&self, bar: &Bar) -> usize {
        bar.length.as_u64().div_ceil(self.spacing.as_u64()) as usize
    }
    fn tick(&self, row: usize) -> ClipTick {
        ClipTick::new(row as u64 * self.spacing.as_u64())
    }
    fn range_ids(&self) -> BTreeSet<NoteId> {
        if self.lane().is_some() {
            return BTreeSet::new();
        }
        if self.origin.is_none() {
            return self.current().into_iter().collect();
        }
        let end = anchor(self.cursor, self.spacing);
        let (start, v) = self.origin.unwrap_or((end, self.voice));
        self.lanes
            .columns
            .iter()
            .enumerate()
            .filter(|(i, _)| (v.min(self.voice)..=v.max(self.voice)).contains(i))
            .flat_map(|(_, lane)| {
                lane.range(start.min(end)..=start.max(end))
                    .map(|(_, (id, _))| *id)
            })
            .collect()
    }
    fn current(&self) -> Option<NoteId> {
        if self.lane().is_some() {
            return None;
        }
        self.lanes
            .columns
            .get(self.voice)?
            .get(&anchor(self.cursor, self.spacing))
            .map(|(id, _)| *id)
    }
    pub fn spacing(&self) -> TickSpan {
        self.spacing
    }
    fn max_voice(&self) -> usize {
        self.lanes.columns.len().max(usize::from(u8::MAX) + 1) - 1
    }
}

impl Tracker {
    pub fn refresh(
        &mut self,
        bar: &Bar,
        spacing: Option<TickSpan>,
        column_mode: ColumnMode,
        changed: bool,
        switched: bool,
        marked: &BTreeSet<NoteId>,
    ) {
        self.digits.clear();
        let previous_mode = self.column_mode;
        let previous_lanes = self.lane_count();
        self.column_mode = column_mode;
        let focused = self.current();
        let grid = bar.source.document().data().editor.row_grid;
        let spacing = spacing.unwrap_or(TickSpan::new(grid.ticks_per_row.as_u64()));
        let zoom = self.spacing != spacing;
        self.spacing = spacing;
        self.lanes = Voices::build(bar, spacing);
        self.automation.read(bar);
        if changed || (self.automation.cursor.is_some() && self.lane().is_none()) {
            // The lane is gone or hidden, and does not take the cursor back later.
            self.automation.cursor = None;
            self.origin = None;
        }
        if changed {
            self.folded.clear();
            self.scroll = Scroll::default();
            self.voice = 0;
            self.cursor = ClipTick::new(0);
        }
        if self.cursor.as_u64() >= bar.length.as_u64() || zoom {
            self.cursor = anchor(self.cursor, spacing).min(self.tick(self.count(bar) - 1));
            self.reveal();
        }
        if switched || changed {
            self.select(bar, marked);
        } else if let Some((tick, voice)) =
            focused.and_then(|id| self.lanes.locate(bar, id, spacing))
            && (tick != anchor(self.cursor, spacing) || voice != self.voice)
        {
            self.cursor = tick;
            self.voice = voice;
            self.reveal();
        }
        // Never reinterpret an old rectangle against different notes after a move,
        // undo, or spacing change.
        // One that began past a new end has rows that are gone.
        let gone = |(at, _): (ClipTick, usize)| at.as_u64() >= bar.length.as_u64();
        if self.origin.is_some_and(gone)
            || self.origin.is_some() && (zoom || &self.range_ids() != marked)
        {
            self.origin = None;
        }
        if previous_mode != column_mode || previous_lanes != self.lane_count() {
            if let Some(size) = self.nav.size.get() {
                self.resize(size, self.nav.metrics.get());
            }
            self.reveal_column();
        }
        self.scroll = self.origin(bar);
        if self.compact_voice(self.voice) {
            self.field = 0;
        }
    }
}

#[cfg(test)]
mod tests;
