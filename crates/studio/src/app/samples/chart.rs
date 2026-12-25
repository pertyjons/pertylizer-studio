use super::*;
use pert_ui::component::*;

enum Chart {
    Wave {
        peaks: Vec<(f32, f32)>,
        markers: Option<(f32, f32)>,
    },
    Keys {
        zones: Vec<SampleZone>,
        selected: Option<SampleZoneId>,
        note: Signal<String>,
        velocity: Signal<String>,
        size: Cell<Option<Size>>,
    },
}
struct Plot {
    title: String,
    chart: Chart,
}

pub(super) fn wave(sample: &SampleAsset, pcm: &CanonicalAsset) -> Result<Element, Error> {
    let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
    let frames = shape.frames().as_u64();
    let channels = usize::try_from(shape.channels().as_u32())?;
    let width = usize::try_from(frames.div_ceil(1024))? * channels;
    let peaks = audio::words(pcm)
        .ok_or("Missing waveform")?
        .chunks(width)
        .map(|bucket| {
            bucket
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .fold((0_f32, 0_f32), |(low, high), v| (low.min(v), high.max(v)))
        })
        .collect();
    let relative = |f: SampleFrame| (f.as_u64() as f32) / (frames as f32);
    let markers = sample
        .defaults()
        .loop_region()
        .map(|l| (relative(l.region().start()), relative(l.region().end())));
    let mode = if markers.is_some() {
        "Loop"
    } else {
        "One shot"
    };
    Ok(Element::new(
        "waveform",
        Plot {
            title: format!("{}   ·   {mode}", sample.name()),
            chart: Chart::Wave { peaks, markers },
        },
    ))
}

pub(super) fn map(
    map: &SampleMap,
    selected: Option<SampleZoneId>,
    note: Signal<String>,
    velocity: Signal<String>,
) -> Element {
    Element::new(
        "zone-map",
        Plot {
            title: format!("{}   ·   Velocity ↑    /    MIDI key →", map.name()),
            chart: Chart::Keys {
                zones: map.zones().to_vec(),
                selected,
                note,
                velocity,
                size: Cell::default(),
            },
        },
    )
}

impl Component for Plot {
    fn reconcile(&mut self, next: Self) -> Option<Invalidation> {
        *self = next;
        Some(Invalidation::Layout)
    }
    fn inspect(&self) -> ComponentDetails {
        ComponentDetails {
            semantics: Some(
                pert_ui::Semantics::new(pert_ui::SemanticRole::Readout).name(self.title.clone()),
            ),
            ..Default::default()
        }
    }
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(480., 320.)?)
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        matches!(self.chart, Chart::Keys { .. })
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let Chart::Keys {
            size,
            note,
            velocity,
            ..
        } = &self.chart
        else {
            return Ok(InputOutcome::Ignored);
        };
        let (Some(size), Some(at), PointerKind::Press(PointerButton::Primary)) =
            (size.get(), cx.to_local(event.position()), event.kind())
        else {
            return Ok(InputOutcome::Ignored);
        };
        let h = size.height() - 74.;
        if h < 50. || size.width() < 80. || at.y() < 32. || at.y() > h + 51. {
            return Ok(InputOutcome::Ignored);
        }
        if let Some(key) = (0..128_u8).find(|n| at.x() < f32::from(n + 1) * size.width() / 128.) {
            note.set(key.to_string())?;
            if at.y() <= h + 32. {
                velocity.set((1. - (at.y() - 32.) / h).clamp(0., 1.).to_string())?;
            }
        }
        Ok(InputOutcome::Handled)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, bounds: Size) -> Result<(), RuntimeError> {
        if let Chart::Keys { size, .. } = &self.chart {
            size.set(Some(bounds));
        }
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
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
        match &self.chart {
            Chart::Wave { peaks, markers } => {
                let dx = w / peaks.len() as f32;
                for (i, &(low, high)) in peaks.iter().enumerate() {
                    let x = i as f32 * dx;
                    let top = high.min(1.);
                    let height = ((top - low.max(-1.)) * h / 2.).max(1.);
                    let role = if markers.is_some_and(|(a, b)| x < w * a || x >= w * b) {
                        Secondary
                    } else {
                        Primary
                    };
                    p.fill_rect(
                        Rect::new(x, 32. + (1. - top) * h / 2., dx.max(1.), height)?,
                        p.color(role),
                    );
                }
                if let Some((a, b)) = markers {
                    for x in [a * w, b * w] {
                        p.fill_rect(Rect::new(x.min(w - 2.), 32., 2., h)?, p.color(OnSurface));
                    }
                }
                for n in 0..4_u8 {
                    caption(p, &format!("{}%", n * 25), f32::from(n) * w / 4., h + 38.)?;
                }
            }
            Chart::Keys {
                zones, selected, ..
            } => {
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
                    let width =
                        f32::from(s.keys().high().as_u8() - s.keys().low().as_u8() + 1) * unit;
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
            }
        }
        Ok(())
    }
}
