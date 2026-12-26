use super::*;
use std::collections::BTreeMap;

struct Pad {
    key: MidiNote,
    zone: Option<SampleZoneId>,
    name: String,
    count: usize,
}

#[derive(Default)]
pub(super) struct Grid {
    pub active: bool,
    key: Option<MidiNote>,
    pub hit: Option<audition::Hit>,
    pads: Vec<Pad>,
    edit: Option<(SampleZoneId, String)>,
    peaks: BTreeMap<SampleZoneId, Vec<f32>>,
    error: Option<String>,
}

impl Grid {
    pub fn reuse_peaks(&mut self, old: &mut Self) {
        self.peaks = std::mem::take(&mut old.peaks);
    }

    pub fn update(
        &mut self,
        cx: &mut UpdateContext,
        c: &Cursor,
        snap: &ProjectSnapshot,
        map: &SampleMap,
        selected: Option<SampleZoneId>,
    ) -> Result<(), RuntimeError> {
        self.active = cx.read_paint(&c.pads.read_only())?;
        cx.read_paint(&c.note.read_only())?;
        cx.read_paint(&c.velocity.read_only())?;
        cx.read_paint(&c.target.read_only())?;
        self.key = fields::key(&c.note).ok();
        self.hit = self.key.and_then(|key| c.hit(snap, key).ok());
        self.pads.clear();
        if self.active {
            self.error = self
                .populate(c, snap, map, selected)
                .err()
                .map(|e| e.to_string());
        }
        Ok(())
    }

    fn populate(
        &mut self,
        c: &Cursor,
        snap: &ProjectSnapshot,
        map: &SampleMap,
        selected: Option<SampleZoneId>,
    ) -> Result<(), Error> {
        let first = pads::bank(self.key.ok_or("Enter a MIDI key from 0 to 127")?);
        let mut source = |z: &SampleZone| -> Result<String, Error> {
            let sample = snap
                .document()
                .data()
                .sampling
                .samples()
                .iter()
                .find(|s| s.id() == z.sample())
                .ok_or("Missing sample")?;
            if let std::collections::btree_map::Entry::Vacant(slot) = self.peaks.entry(z.id()) {
                let words = process::words(asset(snap, sample)?, z.settings().region())?;
                let peaks = words
                    .chunks(words.len().div_ceil(96).max(1))
                    .map(|chunk| {
                        chunk
                            .iter()
                            .map(|x| f32::from_le_bytes(*x).abs())
                            .fold(0., f32::max)
                    })
                    .collect();
                slot.insert(peaks);
            }
            Ok(sample.name().to_owned())
        };
        self.edit = None;
        if let Some(z) = map.zones().iter().find(|z| Some(z.id()) == selected) {
            let r = z.settings().region();
            self.edit = Some((
                z.id(),
                format!(
                    "Editing #{}   ·   {}   ·   {}–{} frames",
                    z.id().as_u64(),
                    source(z)?,
                    r.start().as_u64(),
                    r.end().as_u64()
                ),
            ));
        }
        for n in first..=first + 15 {
            let key = MidiNote::new(n)?;
            let (zone, name, count) = match c.hit(snap, key) {
                Ok(hit) => {
                    let count = map
                        .zones()
                        .iter()
                        .filter(|z| z.settings().keys().holds(hit.pitch))
                        .count();
                    match map.select_zone(hit.pitch, hit.strength) {
                        Some(z) => (Some(z.id()), source(z)?, count),
                        None => (
                            None,
                            if count == 0 { "Empty" } else { "No match" }.into(),
                            count,
                        ),
                    }
                }
                Err(reason) => (None, reason.to_string(), 0),
            };
            self.pads.push(Pad {
                key,
                zone,
                name,
                count,
            });
        }
        Ok(())
    }

    fn height(&self, size: Size) -> f32 {
        if size.height() >= 440. && size.width() >= 480. {
            size.height() - 96.
        } else {
            size.height()
        }
    }
    fn rect(&self, size: Size, k: MidiNote) -> Result<Rect, DrawError> {
        let w = size.width() / 4.;
        let h = self.height(size) / 4.;
        let n = k.as_u8() % 16;
        Ok(Rect::new(
            f32::from(n % 4) * w + 2.,
            f32::from(3 - n / 4) * h + 2.,
            (w - 4.).max(0.),
            (h - 4.).max(0.),
        )?)
    }
    pub fn pick(&self, size: Size, at: Point) -> Option<MidiNote> {
        self.pads
            .iter()
            .find(|pad| self.rect(size, pad.key).is_ok_and(|r| r.contains(at)))
            .map(|p| p.key)
    }

    fn wave(&self, p: &mut Painter, id: SampleZoneId, r: Rect) -> Result<(), DrawError> {
        if let Some(peaks) = self.peaks.get(&id) {
            let width = r.width() / peaks.len() as f32;
            for (i, v) in peaks.iter().enumerate() {
                let height = (r.height() * v.min(1.)).max(1.);
                p.fill_rect(
                    Rect::new(
                        r.x() + i as f32 * width,
                        r.center().y() - height / 2.,
                        width * 0.85,
                        height,
                    )?,
                    p.color(ColorRole::Primary),
                );
            }
        }
        Ok(())
    }

    pub fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        use ColorRole::{OnSurface, Outline, Primary, SurfaceContainer};
        let size = p.size();
        let text = |p: &mut Painter, s: &str, x, y, w: f32, role| -> Result<(), DrawError> {
            let max_chars = (w / 8.) as usize;
            let name = if s.chars().count() > max_chars {
                format!(
                    "{}…",
                    s.chars()
                        .take(max_chars.saturating_sub(1))
                        .collect::<String>()
                )
            } else {
                s.to_owned()
            };
            p.text(&name, Some(w), pert_ui::TextStyle::Caption)?.paint(
                p,
                Point::new(x, y)?,
                p.color(role),
            )?;
            Ok(())
        };
        if let Some(msg) = &self.error {
            return text(p, msg, 4., 4., size.width(), OnSurface);
        }
        for pad in &self.pads {
            let r = self.rect(size, pad.key)?;
            let selected = Some(pad.key) == self.key;
            let ink = if selected { Primary } else { Outline };
            p.fill_rect(r, p.color(ink));
            let edge = if selected { 2. } else { 1. };
            if r.width() < 16. || r.height() < 16. {
                continue;
            }
            let fill = Rect::new(
                r.x() + edge,
                r.y() + edge,
                r.width() - 2. * edge,
                r.height() - 2. * edge,
            )?;
            p.fill_rect(fill, p.color(SurfaceContainer));
            if selected {
                p.fill_rect(fill, p.color(Primary).with_alpha(0.16)?);
            }
            let w = r.width() - 12.;
            let x = r.x() + 6.;
            let mut title = pad.key.as_u8().to_string();
            if r.height() <= 44. {
                if pad.zone.is_some() {
                    title.push_str(&format!("  {}", pad.name));
                } else {
                    title.push_str("  –");
                }
            } else if pad.count > 1 {
                title.push_str(&format!("  ·  {} zones", pad.count));
            }
            text(
                p,
                &title,
                x,
                r.y() + if r.height() < 24. { 0. } else { 3. },
                w,
                if selected { Primary } else { OnSurface },
            )?;
            if r.height() > 44. {
                text(
                    p,
                    &pad.name,
                    x,
                    r.y() + r.height() - 23.,
                    w,
                    if pad.zone.is_some() {
                        OnSurface
                    } else {
                        Outline
                    },
                )?;
            }
            if r.height() > 68.
                && let Some(id) = pad.zone
            {
                self.wave(p, id, Rect::new(x, r.y() + 25., w, r.height() - 50.)?)?;
            }
        }
        let y = self.height(size);
        if y < size.height() {
            let Some((id, label)) = &self.edit else {
                return text(
                    p,
                    "No zone selected",
                    6.,
                    y + 6.,
                    size.width() - 12.,
                    OnSurface,
                );
            };
            text(p, label, 6., y + 6., size.width() - 12., OnSurface)?;
            self.wave(p, *id, Rect::new(6., y + 29., size.width() - 12., 60.)?)?;
        }
        Ok(())
    }
}
