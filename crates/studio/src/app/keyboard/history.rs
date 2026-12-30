//! The latest played keys, and where they fell when a loop was playing.
use super::note_name;
use crate::app::roll::inspector::position;
use pert_ui::component::*;
use perty_core::midi::MidiNote;
use perty_project::notes::ClipTick;
use perty_render::owned_patch::jobs::LoopPassIndex;

const HISTORY_SIZE: usize = 16;

/// A played key. Only a key played over a loop has a place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Recent {
    pub key: MidiNote,
    pub place: Option<(LoopPassIndex, ClipTick)>,
}

impl Recent {
    /// Adds the key to `notes` and drops the oldest one when they are full.
    pub fn add(self, notes: &mut Vec<Self>) {
        if notes.len() >= HISTORY_SIZE {
            let _oldest = notes.remove(0);
        }
        notes.push(self);
    }
}

pub(super) struct History {
    source: ReadSignal<Vec<Recent>>,
    notes: Vec<Recent>,
}

impl History {
    pub fn new(source: ReadSignal<Vec<Recent>>) -> Self {
        Self {
            source,
            notes: Vec::new(),
        }
    }
}

impl Component for History {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.notes = cx.read(&self.source)?;
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(240., 104.)?)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, _: Size) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn inspect(&self) -> ComponentDetails {
        let text = self
            .notes
            .iter()
            .map(|note| match note.place {
                Some((pass, start)) => format!(
                    "{}@{}/{}",
                    note_name(note.key),
                    position(start),
                    pass.as_u64().saturating_add(1)
                ),
                None => note_name(note.key),
            })
            .collect::<Vec<_>>()
            .join(" ");
        ComponentDetails {
            properties: [("notes".to_owned(), pert_ui::InspectValue::Text(text))]
                .into_iter()
                .collect(),
            ..ComponentDetails::default()
        }
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let (w, h) = (p.size().width(), p.size().height());
        if w < 48. || h < 34. {
            return Ok(());
        }
        let ink = p.color(ColorRole::OnSurface);
        let line = p.color(ColorRole::Outline);
        let Some(last) = self.notes.last().map(|note| note.key) else {
            let text = p.text(
                "Play a key to see recent notes",
                Some(w - 20.),
                pert_ui::TextStyle::Caption,
            )?;
            text.paint(
                p,
                Point::new(10., (h - text.size().height()).max(0.) / 2.)?,
                ink,
            )?;
            return Ok(());
        };
        // A position needs a line of its own, and more width than a key name.
        let placed = self.notes.iter().any(|note| note.place.is_some());
        let (least, text) = if placed { (56., 40.) } else { (36., 24.) };
        let slots = (1..=HISTORY_SIZE)
            .rev()
            .find(|&n| w >= n as f32 * least)
            .unwrap_or(1);
        let notes = &self.notes[self.notes.len().saturating_sub(slots)..];
        let high = notes.iter().map(|n| n.key).max().unwrap_or(last).as_u8();
        let low = notes.iter().map(|n| n.key).min().unwrap_or(last).as_u8();
        let span = f32::from(high - low).max(12.);
        let mid = (f32::from(high) + f32::from(low)) / 2.;
        let width = w / slots as f32;
        let plot = (h - text).max(10.);
        for i in 1..slots {
            p.fill_line(Rect::new(width * i as f32, 0., 1., plot)?, line);
        }
        for (i, recent) in notes.iter().enumerate() {
            let note = recent.key;
            let x = i as f32 * width;
            let y = plot / 2. + (mid - f32::from(note.as_u8())) / span * (plot - 10.);
            let color = if i + 1 == notes.len() {
                p.color(ColorRole::Primary)
            } else {
                p.color(ColorRole::Secondary)
            };
            p.draw_shape(
                Rect::new(x + 3., y - 4., width - 6., 8.)?,
                Shape::rounded(Length::new(2.)?),
                ShapeStyle::fill(color),
            )?;
            let place = recent.place.map(|(_, start)| position(start));
            for (line, text) in [Some(note_name(note)), place]
                .into_iter()
                .flatten()
                .enumerate()
            {
                let label = p.text(&text, None, pert_ui::TextStyle::Caption)?;
                label.paint(
                    p,
                    Point::new(
                        x + (width - label.size().width()) / 2.,
                        plot + 2. + line as f32 * 16.,
                    )?,
                    ink,
                )?;
            }
        }
        Ok(())
    }
}
