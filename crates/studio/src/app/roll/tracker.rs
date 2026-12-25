//! A vertical viewport over the same editor. The index points into one revision of the shared projection.
mod settings;
mod voices;
use super::*;
use perty_project::editor::VoiceLaneIndex;
pub(super) use settings::Settings;
use std::collections::BTreeMap;
use voices::Voices;
mod input;
mod inspect;
mod navigation;
mod paint;
mod take;
pub(super) use take::TakeCells;

const ROW: f32 = 23.;
const GUTTER: f32 = 76.;
const VOICE: f32 = 222.;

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
    cursor: ClipTick,
    voice: usize,
    field: usize,
    // Viewport columns, independent of the identities of notes currently displayed.
    folded: BTreeSet<usize>,
    origin: Option<(ClipTick, usize)>,
    first: usize,
    left: usize,
    rows: std::cell::Cell<usize>,
    columns: std::cell::Cell<usize>,
    width: std::cell::Cell<f32>,
    pub compact: bool,
    pub hex: bool,
    pub show_map: bool,
    nav: navigation::Navigation,
    digits: String,
    pub(super) pending: Option<input::Chord>,
}
impl Default for Tracker {
    fn default() -> Self {
        Self {
            enabled: false,
            spacing: STEP,
            lanes: Voices::default(),
            cursor: ClipTick::new(0),
            voice: 0,
            field: 0,
            folded: BTreeSet::new(),
            origin: None,
            first: 0,
            left: 0,
            rows: std::cell::Cell::new(1),
            columns: std::cell::Cell::new(1),
            width: std::cell::Cell::new(VOICE),
            compact: false,
            hex: true,
            show_map: true,
            nav: navigation::Navigation::default(),
            digits: String::new(),
            pending: None,
        }
    }
}
impl Tracker {
    pub fn cancel(&mut self) {
        self.pending = None;
        self.origin = None;
        self.cancel_navigation();
        self.digits.clear();
    }
    pub fn follow(&mut self, at: ClipTick) {
        self.first =
            ((at.as_u64() / self.spacing.as_u64()) as usize).saturating_sub(self.rows.get() / 2);
    }
    // Layout can grow without an input event. Always use the visible origin
    // for drawing, hit testing and the next scroll gesture.
    fn top(&self, bar: &Bar) -> usize {
        self.first
            .min(self.count(bar).saturating_sub(self.rows.get()))
    }
    fn extent(&self) -> usize {
        self.lanes
            .columns
            .len()
            .max(self.voice + 1)
            .max(self.columns.get())
    }
    fn available(&self) -> f32 {
        self.nav.size.get().map_or_else(
            || self.width.get() * self.columns.get() as f32,
            |size| (size.width() - GUTTER - self.nav.metrics.get().lane()).max(1.),
        )
    }
    // Count backwards so folding an earlier voice never pushes a visible
    // target off screen or leaves a blank strip at the right scroll limit.
    fn aligned_left(&self, end: usize) -> usize {
        let mut room = self.available();
        let count = (0..end)
            .rev()
            .take_while(|&v| {
                room -= self.voice_width(v);
                room >= -0.01
            })
            .count();
        end.saturating_sub(count.max(1))
    }
    fn max_left(&self) -> usize {
        self.aligned_left(self.extent())
    }
    fn leftmost(&self) -> usize {
        self.left.min(self.max_left())
    }
    fn compact_voice(&self, voice: usize) -> bool {
        self.compact || self.folded.contains(&voice)
    }
    fn voice_width(&self, voice: usize) -> f32 {
        if self.compact_voice(voice) {
            self.width.get().min(62.)
        } else {
            self.width.get()
        }
    }
    fn visible(&self) -> impl Iterator<Item = (usize, f32, f32)> + '_ {
        let end = GUTTER + self.available();
        (self.leftmost()..=self.max_voice()).scan(GUTTER, move |x, v| {
            let w = self.voice_width(v);
            let start = *x;
            *x += w;
            (*x <= end + 0.01).then_some((v, start, w))
        })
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
        self.rows
            .set(((size.height() / ROW) as usize).saturating_sub(1).max(1));
        let width = (size.width() - GUTTER - metrics.lane()).max(1.);
        self.width.set(if self.compact {
            62_f32.min(width)
        } else {
            VOICE.min(width)
        });
        self.columns
            .set(((width / self.width.get()) as usize).max(1));
    }
    fn reveal(&mut self) {
        let row = (self.cursor.as_u64() / self.spacing.as_u64()) as usize;
        self.first = self
            .first
            .clamp((row + 1).saturating_sub(self.rows.get()), row);
        self.left = self
            .leftmost()
            .clamp(self.aligned_left(self.voice + 1), self.voice);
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
        self.lanes
            .columns
            .get(self.voice)?
            .get(&anchor(self.cursor, self.spacing))
            .map(|(id, _)| *id)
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
        changed: bool,
        switched: bool,
        marked: &BTreeSet<NoteId>,
    ) {
        self.digits.clear();
        let focused = self.current();
        let grid = bar.source.document().data().editor.row_grid;
        let spacing = spacing.unwrap_or(TickSpan::new(grid.ticks_per_row.as_u64()));
        let zoom = self.spacing != spacing;
        self.spacing = spacing;
        self.lanes = Voices::build(bar, spacing);
        if changed {
            self.folded.clear();
            self.first = 0;
            self.left = 0;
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
        if self.origin.is_some() && (zoom || &self.range_ids() != marked) {
            self.origin = None;
        }
        self.first = self.top(bar);
        self.left = self.leftmost();
        if self.compact_voice(self.voice) {
            self.field = 0;
        }
    }
}

#[cfg(test)]
mod tests;
