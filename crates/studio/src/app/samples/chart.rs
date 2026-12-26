mod grid;
use super::*;
use audition::Cursor;
use pert_ui::component::*;

struct Plot {
    editor: Rc<Editor>,
    title: String,
    snap: ProjectSnapshot,
    map: SampleMap,
    grid: grid::Grid,
    selected: Option<SampleZoneId>,
    cursor: Cursor,
    size: Cell<Option<Size>>,
}
pub(super) fn map(
    editor: Rc<Editor>,
    snap: ProjectSnapshot,
    map: &SampleMap,
    selected: Option<SampleZoneId>,
    cursor: Cursor,
) -> Element {
    Element::new(
        "zone-map",
        Plot {
            editor,
            title: format!("{}   ·   Velocity ↑    /    MIDI key →", map.name()),

            snap,
            map: map.clone(),
            grid: Default::default(),
            selected,
            cursor,
            size: Cell::default(),
        },
    )
}

impl Component for Plot {
    fn reconcile(&mut self, mut next: Self) -> Option<Invalidation> {
        if next.snap.revision() == self.snap.revision() && next.map.id() == self.map.id() {
            next.grid.reuse_peaks(&mut self.grid);
        }
        *self = next;
        Some(Invalidation::Layout)
    }
    fn inspect(&self) -> ComponentDetails {
        ComponentDetails {
            semantics: Some(
                pert_ui::Semantics::new(pert_ui::SemanticRole::Readout).name(if self.grid.active {
                    format!("{} · Drum Pads", self.map.name())
                } else {
                    self.title.clone()
                }),
            ),
            ..Default::default()
        }
    }
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.grid
            .update(cx, &self.cursor, &self.snap, &self.map, self.selected)
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(480., 320.)?)
    }
    fn focusable(&self) -> bool {
        true
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if keyboard.modifiers().primary() || keyboard.modifiers().alt {
            return Ok(InputOutcome::Ignored);
        }
        let code = event.code;
        let typed = crate::app::keyboard::pitch(event, keyboard, MidiNote::C4);
        if typed.is_none()
            && !matches!(
                code,
                KeyCode::Space
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::ArrowDown
                    | KeyCode::ArrowUp
                    | KeyCode::ArrowLeft
                    | KeyCode::ArrowRight
            )
        {
            return Ok(InputOutcome::Ignored);
        }
        if event.transition == KeyTransition::Pressed {
            let cursor = self.cursor.clone();
            self.editor.run(move |e, s| {
                if let Some(key) = typed {
                    return cursor.choose(e, s, key, true);
                }
                if code == KeyCode::Space {
                    return cursor.play(e, s);
                }
                if let Some(key) = pads::step(fields::key(&cursor.note)?, code) {
                    cursor.choose(e, s, key, false)?;
                }
                Ok(())
            })(cx)?;
        }
        Ok(InputOutcome::Handled)
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        true
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let size = &self.size;
        let (Some(size), Some(at), PointerKind::Press(PointerButton::Primary)) =
            (size.get(), cx.to_local(event.position()), event.kind())
        else {
            return Ok(InputOutcome::Ignored);
        };
        if self.grid.active {
            if let Some(key) = self.grid.pick(size, at) {
                cx.request_focus();
                let c = self.cursor.clone();
                self.editor.run(move |e, s| c.choose(e, s, key, true))(cx)?;
            }
            return Ok(InputOutcome::Handled);
        }
        let h = size.height() - 74.;
        if h < 50. || size.width() < 80. || at.y() < 32. || at.y() > h + 51. {
            return Ok(InputOutcome::Ignored);
        }
        if let Some(key) = (0..128_u8).find(|n| at.x() < f32::from(n + 1) * size.width() / 128.) {
            cx.request_focus();
            self.cursor.note.set(key.to_string())?;
            if at.y() <= h + 32. {
                self.cursor
                    .velocity
                    .set((1. - (at.y() - 32.) / h).clamp(0., 1.).to_string())?;
            }
        }
        Ok(InputOutcome::Handled)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, bounds: Size) -> Result<(), RuntimeError> {
        self.size.set(Some(bounds));
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        if self.grid.active {
            return self.grid.paint(p);
        }
        use ColorRole::{OnSurface, Outline, Primary, Secondary, SurfaceContainer};
        let w = p.size().width();
        let h = p.size().height() - 74.;
        if w < 80. || h < 50. {
            return Ok(());
        }
        let caption = |p: &mut Painter, text: &str, x, y| -> Result<(), DrawError> {
            p.text(text, Some(w - x), pert_ui::TextStyle::Caption)?
                .paint(p, Point::new(x, y)?, p.color(OnSurface))?;
            Ok(())
        };
        caption(p, &self.title, 6., 3.)?;
        p.fill_rect(Rect::new(0., 32., w, h)?, p.color(SurfaceContainer));
        for n in 1..8_u8 {
            p.fill_line(
                Rect::new(0., 32. + f32::from(n) * h / 8., w, 1.)?,
                p.color(Outline),
            );
        }
        let selected = &self.selected;
        let zones = self.map.zones();
        let unit = w / 128.;
        for note in 0..128_u8 {
            let x = f32::from(note) * unit;
            let black = matches!(note % 12, 1 | 3 | 6 | 8 | 10);
            if note % 12 == 0 {
                p.fill_line(
                    Rect::new(x, 32., 1., h)?,
                    p.color(Outline).with_alpha(0.38)?,
                );
                if w > 340. || note % 24 == 0 {
                    caption(p, &note.to_string(), x, h + 52.)?;
                }
            }
            p.fill_rect(
                Rect::new(
                    x,
                    h + 33.,
                    (unit - 0.6).max(0.5),
                    if black { 11. } else { 18. },
                )?,
                p.color(if black { Outline } else { OnSurface }),
            );
        }
        for z in zones
            .iter()
            .filter(|z| Some(z.id()) != *selected)
            .chain(zones.iter().filter(|z| Some(z.id()) == *selected))
        {
            let s = z.settings();
            let x = f32::from(s.keys().low().as_u8()) * unit;
            let width = f32::from(s.keys().high().as_u8() - s.keys().low().as_u8() + 1) * unit;
            let top = fields::level(s.velocities().high());
            let y = 32. + h * (1. - top);
            let height = ((top - fields::level(s.velocities().low())) * h).max(2.);
            let active = Some(z.id()) == *selected;
            let ink = p.color(if active { Primary } else { Secondary });
            p.fill_rect(
                Rect::new(x, y, width, height)?,
                ink.with_alpha(if active { 0.25 } else { 0.10 })?,
            );
            for edge in [y, y + height - 2.] {
                p.fill_rect(Rect::new(x, edge, width, 2.)?, ink);
            }
            for edge in [x, x + width - 1.] {
                p.fill_rect(Rect::new(edge, y, 1., height)?, ink);
            }
            if active {
                let root = f32::from(s.root_key().as_u8()) * unit;
                p.fill_rect(Rect::new(root, h + 33., unit, 18.)?, ink);
            }
            if width > 50. && height > 24. {
                let label = if width > 190. {
                    format!(
                        "#{}    Keys {}–{}    Root {}",
                        z.id().as_u64(),
                        s.keys().low().as_u8(),
                        s.keys().high().as_u8(),
                        s.root_key().as_u8()
                    )
                } else {
                    format!("#{}", z.id().as_u64())
                };
                caption(p, &label, x + 4., y + 3.)?;
            }
        }
        if let Some(hit) = &self.grid.hit {
            let x = (f32::from(hit.pitch.as_u8()) + 0.5) * unit;
            let y = 32. + h * (1. - fields::level(hit.strength));
            p.fill_line(
                Rect::new(x, 32., 1., h)?,
                p.color(OnSurface).with_alpha(0.65)?,
            );
            p.fill_rect(
                Rect::new((x - 3.).max(0.), y - 3., 6., 6.)?,
                p.color(OnSurface),
            );
        }
        Ok(())
    }
}
