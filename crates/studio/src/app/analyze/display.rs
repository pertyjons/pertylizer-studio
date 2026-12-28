use super::*;
use crate::components::{status, toolbar};
use pert_ui::{RegionLayout, ToolWindow, component::*};
struct Graph {
    frame: ReadSignal<Frame>,
    current: Frame,
    compare: ReadSignal<bool>,
    show: bool,
    single: Option<usize>,
    enabled: Arc<AtomicBool>,
    opened: std::rc::Rc<std::cell::Cell<bool>>,
}

/// What a choice's button shows.
enum Face {
    Letter(&'static str),
    Icon(pert_ui::IconGlyph),
}

impl Editor {
    pub(in crate::app) fn readings(&self) -> Result<ReadSignal<String>, RuntimeError> {
        self.frame.read_only().map(|f| f.0.details.clone())
    }
    pub(in crate::app) fn meter(&self) -> Result<ReadSignal<String>, RuntimeError> {
        self.frame.read_only().map(|f| {
            if f.0.clip.is_some() {
                format!("{} · {}", f.0.status, f.0.details)
            } else {
                String::new()
            }
        })
    }
    /// Sends the action for the shown capture, or says why it cannot. An action
    /// that needs a capture returns none without one.
    fn send(
        &self,
        action: impl Fn(&Frame) -> Option<Action> + 'static,
    ) -> impl Fn() -> Result<(), RuntimeError> + 'static {
        let cancellation = self.jobs.cancellation.clone();
        let enabled = self.enabled.clone();
        let tx = self.actions.clone();
        let signal = self.frame.clone();
        let message = self.message.clone();
        move || {
            let current = signal.get()?;
            let Some(request) = action(&current) else {
                return message.set("Play a note first".into());
            };
            if matches!(request, Action::Delta) && !current.0.has_reference {
                return message.set("Pin a compatible A first".into());
            }
            if matches!(request, Action::Freeze(_)) {
                cancellation.cancel();
            }
            if matches!(request, Action::Freeze(None)) {
                enabled.store(true, Ordering::Release);
            }
            message.set(match tx.try_send(request) {
                Ok(()) => String::new(),
                Err(TrySendError::Full(_)) => "Analysis busy".into(),
                Err(TrySendError::Disconnected(_)) => "Analysis unavailable".into(),
            })
        }
    }

    /// The sources of the patch's probes and the Mod Grids, or those of the mixer.
    fn tap_list(&self, frame: &ReadSignal<Frame>, probes: bool) -> Result<Element, RuntimeError> {
        let pick = self.picker();
        let notice = self.message.clone();
        let list = Dynamic::new(frame.map(|f| f.0.targets.clone())?, move |_, targets| {
            let mut rows = Vec::new();
            for (target, name) in targets
                .iter()
                .filter(|(t, _)| (is_probe(t) || is_control(t)) == probes)
            {
                let source = target.clone();
                let key = format!("tap-{target:?}");
                let notice = notice.clone();
                let pick = pick.clone();
                rows.push(toolbar::explained(
                    &key,
                    Button::new(name.clone(), move |_| {
                        notice.set(if pick(source.clone())? {
                            String::new()
                        } else {
                            "Cannot switch source".into()
                        })
                    }),
                    if is_probe(target) || is_control(target) {
                        format!("Analyze {name}")
                    } else {
                        format!("Analyze {name} after its fader")
                    },
                ));
            }
            if rows.is_empty() {
                rows.push(crate::components::panels::form(vec![
                    Label::new(if probes {
                        "Play a key or start transport"
                    } else {
                        "Start playback"
                    })
                    .key("idle"),
                ]));
            }
            Column::new(rows).gap(4).key("destinations")
        });
        Ok(list.key(if probes {
            "patch-targets"
        } else {
            "mix-targets"
        }))
    }

    /// Buttons for one choice, with the current one lit.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        key: &str,
        current: impl Fn(&View) -> T + 'static,
        action: impl Fn(T) -> Action + Copy + 'static,
        options: impl IntoIterator<Item = (&'static str, T, Face, &'static str)>,
    ) -> Result<Element, RuntimeError> {
        let options: Vec<_> = options
            .into_iter()
            .map(|(key, value, face, help)| {
                let send = std::rc::Rc::new(self.send(move |_| Some(action(value))));
                (key, value, face, help, send)
            })
            .collect();
        let current = self.frame.read_only().map(move |f| current(&f.0))?;
        Ok(Dynamic::new(current, move |_, current| {
            Row::new(options.iter().map(|(key, value, face, help, send)| {
                let send = send.clone();
                let toggle =
                    pert_ui::InlineToggle::controlled(current == value, *help, move |_, _| send());
                match face {
                    Face::Letter(letter) => toggle.glyph(*letter),
                    Face::Icon(icon) => toggle.icon(icon.clone()),
                }
                .key(*key)
            }))
            .gap(MetricRole::IconGap)
            .key("options")
        })
        .key(key.to_owned()))
    }

    /// The Analyze tab's own toolbar.
    fn tools(
        &self,
        ui: &Runtime,
        session: &crate::app::Session,
        compare: &Signal<bool>,
    ) -> Result<Element, RuntimeError> {
        use crate::app::{preview::Workspace, workspace::Editor as Destination};
        let nav = &session.nav;
        let icons = &nav.icons.tools;
        let live = self.send(|_| Some(Action::Freeze(None)));
        let freeze = self.send(|f| f.0.clip.clone().map(|clip| Action::Freeze(Some(clip))));
        let pin = self.send(|f| f.0.clip.is_some().then(|| Action::Pin(f.clone())));
        let delta = self.send(|_| Some(Action::Delta));
        let enabled = self.enabled.clone();
        let notice = self.message.clone();
        let samples = std::rc::Rc::downgrade(&session.samples);
        let selected = self.frame.clone();
        let destination = Destination::Preview(Workspace::Samples);
        let mut open = nav.open(destination);
        let help = "Open Samples at the analyzed sample";
        let samples = toolbar::action(
            "open-samples",
            destination.icon(&nav.icons),
            "Samples",
            help,
            true,
            move |cx| {
                if let Some(source) = selected.get()?.0.clip.as_ref().and_then(|c| c.sample)
                    && let Some(editor) = samples.upgrade()
                {
                    editor.reveal(cx, source)?;
                }
                open(cx)
            },
        );
        let channels = self.choice(
            "channel",
            |view| view.channel,
            Action::Channel,
            [
                (
                    "left",
                    Channel::Left,
                    Face::Letter("L"),
                    "Analyze the left channel",
                ),
                (
                    "right",
                    Channel::Right,
                    Face::Letter("R"),
                    "Analyze the right channel",
                ),
                (
                    "mid",
                    Channel::Mid,
                    Face::Letter("M"),
                    "Analyze the mid signal (L + R)",
                ),
                (
                    "side",
                    Channel::Side,
                    Face::Letter("S"),
                    "Analyze the side signal (L − R)",
                ),
            ],
        )?;
        let position = self.choice(
            "span",
            |view| view.position,
            Action::At,
            [
                (
                    "attack",
                    Position::Start,
                    Face::Icon(icons.span_start.clone()),
                    "Analyze the start of the capture",
                ),
                (
                    "middle",
                    Position::Middle,
                    Face::Icon(icons.span_middle.clone()),
                    "Analyze the middle of the capture",
                ),
                (
                    "end",
                    Position::End,
                    Face::Icon(icons.span_end.clone()),
                    "Analyze the end of the capture",
                ),
            ],
        )?;
        toolbar::Tools::default()
            .group([
                toolbar::action(
                    "resume-live",
                    icons.live.clone(),
                    "Live",
                    "Follow the live signal",
                    true,
                    move |_| live(),
                ),
                toolbar::action(
                    "freeze",
                    icons.freeze.clone(),
                    "Freeze",
                    "Hold the shown capture",
                    true,
                    move |_| freeze(),
                ),
                toolbar::action(
                    "disarm",
                    icons.live_off.clone(),
                    "Disarm",
                    "Stop new captures until Live is pressed",
                    true,
                    move |_| {
                        enabled.store(false, Ordering::Release);
                        notice.set("New captures off · Live to resume".into())
                    },
                ),
            ])
            .group([
                toolbar::primary(
                    "pin-a",
                    nav.icons.audio_capture.clone(),
                    "Pin A",
                    "Keep the shown capture as reference A",
                    move |_| pin(),
                ),
                toolbar::toggle(
                    "compare",
                    compare,
                    icons.compare.clone(),
                    "Show reference A behind the current capture B",
                ),
                toolbar::explained(
                    "difference",
                    Button::new("B − A", move |_| delta()).frameless(),
                    "Show or hide the difference between B and A",
                ),
            ])
            .group([channels])
            .group([position])
            .links([samples, nav.link(Destination::Preview(Workspace::Mixer))])
            .build(ui, "analyze-actions")
    }

    pub(in crate::app) fn view(
        &self,
        ui: &Runtime,
        session: &crate::app::Session,
    ) -> Result<Element, RuntimeError> {
        let icons = &session.nav.icons;
        let compare = ui.signal(true);
        let frame = self.frame.read_only();
        let initial = frame.get()?;
        let graph = |key: &str, single| {
            Element::new(
                key.to_owned(),
                Graph {
                    frame: frame.clone(),
                    current: initial.clone(),
                    single,
                    compare: compare.read_only(),
                    show: true,
                    enabled: self.enabled.clone(),
                    opened: self.opened.clone(),
                },
            )
        };
        let tools = self.tools(ui, session, &compare)?;
        let probes = self.tap_list(&frame, true)?;
        let buses = self.tap_list(&frame, false)?;
        let signal = ReadSignal::combine((&frame, &self.revision), |(f, revision)| {
            if f.0
                .clip
                .as_ref()
                .and_then(|c| c.receipt.map(|r| r.revision).or(c.sample_revision))
                .is_some_and(|r| revision.is_some_and(|rev| r != rev))
            {
                format!("Different revision · {}", f.0.status)
            } else {
                f.0.status.clone()
            }
        })?;
        let monitor = |key: &str, single| {
            RegionLayout::new()
                .fixed()
                .top(crate::components::panels::form(vec![
                    Label::new(signal.clone()).key("source"),
                ]))
                .center(graph(key, single))
                .key(format!("{key}-panel"))
        };
        let center = self.detail.tabs(graph("comparison", None), icons);
        let layout = crate::components::panels::editor(center, &self.panels, icons)
            .detachable(true)
            .window(
                ToolWindow::new("render-settings", "Render", self.render_panel(ui, session)?)
                    .icon(icons.render_note.clone())
                    .extent(Length::new(220.)?)
                    .edge(pert_ui::ToolEdge::Right),
            )
            .window(
                ToolWindow::new(
                    "browser",
                    "Sources",
                    pert_ui::ScrollArea::new(probes).key("source-scroll"),
                )
                .icon(icons.signal_source.clone())
                .extent(crate::components::panels::BROWSER_WIDTH.into())
                .expanded(true),
            )
            .window(
                ToolWindow::new(
                    "buses",
                    "Mixer taps",
                    pert_ui::ScrollArea::new(buses).key("tap-scroll"),
                )
                .icon(icons.mixer_tap.clone())
                .extent(crate::components::panels::BROWSER_WIDTH.into())
                .group(pert_ui::StripeGroup::End)
                .expanded(true),
            )
            .window(
                ToolWindow::new("scope-tool", "Scope", monitor("scope-graph", Some(0)))
                    .icon(icons.module("oscilloscope"))
                    .edge(pert_ui::ToolEdge::Right)
                    .extent(Length::new(350.)?),
            )
            .window(
                ToolWindow::new(
                    "spectrum-tool",
                    "Spectrum",
                    monitor("spectrum-graph", Some(1)),
                )
                .icon(icons.module("spectrum_analyzer"))
                .edge(pert_ui::ToolEdge::Right)
                .extent(Length::new(350.)?),
            )
            .window(
                ToolWindow::new(
                    "levels-tool",
                    "Levels",
                    crate::components::panels::form(vec![
                        Label::new(signal.clone()).key("source"),
                        Label::new(self.readings()?).key("levels"),
                    ]),
                )
                .icon(icons.module("level_meter"))
                .edge(pert_ui::ToolEdge::Right),
            )
            .window(
                ToolWindow::new(
                    "playback-tool",
                    "Playback",
                    crate::components::panels::form(vec![
                        Label::new(session.audition.load().map(|text| {
                            if text.is_empty() {
                                "Play something to see how long it takes to render".to_owned()
                            } else {
                                text.clone()
                            }
                        })?)
                        .key("render-times"),
                    ]),
                )
                .icon(icons.tools.live.clone())
                .edge(pert_ui::ToolEdge::Right),
            );
        // The readings are the view's resting status.
        let hint = frame.map(|f| {
            if f.0.details.is_empty() {
                "Play a note, or choose a mixer tap, to analyze it".to_owned()
            } else {
                f.0.details.clone()
            }
        })?;
        Ok(RegionLayout::new()
            .fixed()
            .top(
                Column::new([
                    tools,
                    Container::new(Label::new(signal.clone()).key("signal"))
                        .padding_x(MetricRole::ControlPaddingX)
                        .key("signal-row"),
                ])
                .align(pert_ui::Align::Stretch)
                .key("analysis-header"),
            )
            .center(layout.key("local-tools"))
            .bottom(status::line("notice", &self.message.read_only(), &hint)?)
            .key("preview"))
    }
}
impl Component for Graph {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.current = cx.read(&self.frame)?;
        self.show = cx.read(&self.compare)?;
        Ok(())
    }
    fn inspect(&self) -> pert_ui::ComponentDetails {
        let shown = self.current.0.scenes.iter().enumerate();
        let shown = shown.filter(|(at, _)| self.single.is_none_or(|only| only == *at));
        traces::details(&shown.map(|(_, scene)| scene).collect::<Vec<_>>())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(500., 360.)?)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, _: Size) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        if !self.opened.replace(true) {
            self.enabled.store(true, Ordering::Release);
        }
        let scenes = &self.current.0.scenes;
        if scenes.is_empty() {
            return Ok(());
        }
        if let Some(index) = self.single
            && let Some(s) = scenes.get(index)
        {
            return paint_scene(p, s, 0., p.size().height(), self.show);
        }
        let height = p.size().height() / scenes.len() as f32;
        for (i, s) in scenes.iter().enumerate() {
            paint_scene(p, s, i as f32 * height, height, self.show)?;
        }
        Ok(())
    }
}

pub(super) fn paint_scene(
    p: &mut Painter,
    scene: &VizScene,
    top: f32,
    height: f32,
    show: bool,
) -> Result<(), DrawError> {
    use ColorRole::{OnSurface, Outline, Primary, Secondary};
    let w = p.size().width() - 16.;
    let h = height - 48.;
    if w < 80. || h < 32. {
        return Ok(());
    }
    let point = |v: VizPoint| {
        Point::new(
            8. + w * v.x.clamp(0., 1.),
            top + 26. + h * v.y.clamp(0., 1.),
        )
    };
    if !show && scene.title == "Spectrum A/B Delta" {
        return p
            .text(
                "Enable Compare with A or exit B − A",
                Some(w),
                pert_ui::TextStyle::Caption,
            )?
            .paint(p, Point::new(8., top + 2.)?, p.color(OnSurface));
    }
    p.text(&scene.title, Some(w), pert_ui::TextStyle::Caption)?
        .paint(p, Point::new(8., top + 2.)?, p.color(OnSurface))?;
    let mut last_y = f32::NEG_INFINITY;
    for item in &scene.primitives {
        match item {
            VizPrimitive::RangeBand {
                horizontal: false,
                start,
                end,
                ..
            } => {
                for x in [start, end] {
                    p.fill_line(Rect::new(8. + x * w, top + 26., 2., h)?, p.color(Secondary));
                }
            }
            VizPrimitive::Heatmap2D {
                width,
                height,
                values,
                ..
            } if *width > 0 && *height > 0 => {
                let dx = w / *width as f32;
                let dy = h / *height as f32;
                for (i, &v) in values.iter().enumerate() {
                    if v < 0.03 {
                        continue;
                    }
                    let color = pert_ui::Color::from_srgb8(
                        (255. * v * v) as u8,
                        (245. * v) as u8,
                        (225. * (1. - (v * 1.6 - 1.).abs())) as u8,
                        255,
                    );
                    p.fill_rect(
                        Rect::new(
                            8. + dx * (i % width) as f32,
                            top + 26. + dy * (i / width) as f32,
                            dx + 0.25,
                            dy + 0.25,
                        )?,
                        color,
                    );
                }
            }
            VizPrimitive::ScatterCloud { points, .. } => {
                for v in points {
                    let pos = point(VizPoint::new(v.x, v.y))?;
                    p.fill_rect(Rect::new(pos.x(), pos.y(), 1.8, 1.8)?, p.color(Primary));
                }
            }
            VizPrimitive::MeterBar {
                rect,
                vertical: true,
                fill_norm,
                rms_norm,
                peak_hold_norm,
                clipped,
                ..
            } => {
                let x = 8. + rect.x * w;
                let y = top + 26. + (rect.y + rect.height) * h;
                let span = rect.height * h;
                let height = span * fill_norm;
                p.fill_rect(
                    Rect::new(x, y - height, rect.width * w, height)?,
                    p.color(if *clipped { ColorRole::Error } else { Primary }),
                );
                for norm in [rms_norm, peak_hold_norm].into_iter().flatten() {
                    p.fill_line(
                        Rect::new(x, y - span * norm, rect.width * w, 2.)?,
                        p.color(OnSurface),
                    );
                }
            }
            VizPrimitive::MarkerLine {
                horizontal: false,
                pos,
                ..
            } => {
                p.fill_line(
                    Rect::new(8. + pos * w, top + 26., 1., h)?,
                    p.color(Secondary),
                );
            }
            VizPrimitive::GridLine {
                start,
                end,
                role: VizRole::GridMajor,
            } => {
                let a = point(*start)?;
                let b = point(*end)?;
                p.fill_line(
                    Rect::new(
                        a.x().min(b.x()),
                        a.y().min(b.y()),
                        (a.x() - b.x()).abs().max(1.),
                        (a.y() - b.y()).abs().max(1.),
                    )?,
                    p.color(Outline),
                );
            }
            VizPrimitive::MarkerLine {
                horizontal: true,
                pos,
                label,
                ..
            } => {
                let y = top + 26. + h * pos;
                p.fill_line(Rect::new(8., y, w, 1.)?, p.color(OnSurface));
                if let Some(text) = label {
                    p.text(text, Some(56.), pert_ui::TextStyle::Caption)?
                        .paint(p, Point::new(w - 48., y - 16.)?, p.color(OnSurface))?;
                }
            }
            VizPrimitive::Label { at, text, .. } if at.x <= 0.02 => {
                let y = point(*at)?.y();
                if (y - last_y).abs() >= 16. {
                    last_y = y;
                    p.text(text, Some(60.), pert_ui::TextStyle::Caption)?
                        .paint(p, Point::new(8., y - 8.)?, p.color(OnSurface))?;
                }
            }
            VizPrimitive::Label { at, text, .. } if at.y > 0.96 && at.x > 0.02 => {
                let x = (point(*at)?.x() - 14.).clamp(0., w - 32.);
                p.text(text, Some(46.), pert_ui::TextStyle::Caption)?
                    .paint(p, Point::new(x, top + height - 21.)?, p.color(OnSurface))?;
            }
            VizPrimitive::Polyline {
                points,
                role,
                stroke_width,
            } if points.len() > 1 => {
                if !show && *role == VizRole::ReferenceTrace {
                    continue;
                }
                let color = p.color(
                    if matches!(
                        role,
                        VizRole::ReferenceTrace | VizRole::SecondaryTrace | VizRole::PeakHold
                    ) {
                        Secondary
                    } else {
                        Primary
                    },
                );
                let pts = points
                    .iter()
                    .copied()
                    .map(point)
                    .collect::<Result<Vec<_>, _>>()?;
                p.stroke_polyline(&pts, StrokeStyle::new(Length::new(*stroke_width)?), color)?;
            }
            VizPrimitive::MinMaxBand {
                xs,
                y_top,
                y_bottom,
                role,
            } => {
                for ((&x, &a), &b) in xs.iter().zip(y_top).zip(y_bottom) {
                    let pos = point(VizPoint::new(x, a))?;
                    p.fill_line(
                        Rect::new(
                            pos.x(),
                            pos.y(),
                            1.,
                            ((b.clamp(0., 1.) - a.clamp(0., 1.)) * h).max(1.),
                        )?,
                        p.color(if *role == VizRole::SecondaryTrace {
                            Secondary
                        } else {
                            Primary
                        }),
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}
