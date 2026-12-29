mod navigation;
mod paint;
use super::*;
use navigation::Navigation;
use pert_ui::component::*;
use pert_ui_extras::plot::{Plot, PlotAxis, PlotAxisStyle, PlotSeries, PlotStyle};

const MAP: f32 = crate::components::interval::MAP_HEIGHT;
const HEADER: f32 = MAP + 26.;
const RULER: f32 = 26.;
// The pinned Plot reserves 52 logical pixels on each untitled axis, even
// without ticks. Place only the data rectangle inside the editing surface.
const GUTTER: f32 = 52.;

pub(super) fn data(
    pcm: &CanonicalAssetLease,
    region: SampleRegion,
    id: &PlotSeriesId,
) -> Result<PlotData, Error> {
    let shape = pcm.asset().pcm_shape().ok_or("Missing PCM")?;
    let channels = usize::try_from(shape.channels().as_u32())?;
    let words = process::words(pcm.asset(), region)?;
    let count = words.len() / channels;
    let stride = count.div_ceil(2048);
    let decode = |word: &[u8; 4]| f64::from(f32::from_le_bytes(*word));
    let series = if stride == 1 && channels == 1 {
        PlotSeries::line(
            id.clone(),
            words
                .iter()
                .enumerate()
                .map(|(i, w)| (i as f64 / count as f64, decode(w)))
                .chain(words.last().map(|w| (1., decode(w)))),
        )?
    } else {
        let mut peaks = Vec::with_capacity(count.div_ceil(stride) * 2);
        for (i, bucket) in words.chunks(stride * channels).enumerate() {
            let (lo, hi) = bucket
                .iter()
                .map(decode)
                .fold((0_f64, 0_f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let first = i * stride;
            let last = first + bucket.len() / channels;
            peaks.push((first as f64 / count as f64, lo, hi));
            peaks.push(((last as f64 - 0.01) / count as f64, lo, hi));
        }
        PlotSeries::band(id.clone(), [peaks])?
    };
    Ok(PlotData::new([
        series.style(PlotStyle::default().role(ColorRole::Primary))
    ])?)
}

pub(super) fn wave(
    editor: Rc<Editor>,
    sample: &SampleAsset,
    state: State,
    bounds: RangeFields,
    shape: PcmShape,
    position: ReadSignal<Vec<(SampleId, SampleFrame)>>,
) -> Result<Element, Error> {
    let axis = || PlotAxisStyle::default().ticks(false).grid(false);
    let data = state.window.read_only().map(|(_, data)| data.clone())?;
    let plot = Plot::bound(PlotAxis::linear(0., 1.)?, PlotAxis::linear(-1., 1.)?, data)
        .x_style(axis())
        .y_style(axis())
        .legend(false)
        .disabled()
        .key("pcm-plot")
        .with_label("Waveform");
    let mini = Plot::new(
        PlotAxis::linear(0., 1.)?,
        PlotAxis::linear(-1., 1.)?,
        state.overview.series().iter().cloned(),
    )?
    .x_style(axis())
    .y_style(axis())
    .legend(false)
    .disabled()
    .key("pcm-overview")
    .with_label("Waveform overview");
    Ok(Element::new(
        "waveform",
        Wave {
            editor,
            position,
            head: None,
            name: sample.name().to_owned(),
            shape,
            window: state.window.get()?.0,
            bounds,
            saved: sample.defaults().loop_region().map(SampleLoop::region),
            initial: sample.defaults().crop().unwrap_or(state.full),
            state,
            selection: None,
            repeat: None,
            previewing_loop: false,
            drag: None,
            size: Cell::default(),
            children: vec![plot, mini],
            navigation: None,
            continuous: None,
        },
    ))
}

struct Drag {
    anchor: SampleFrame,
    pressed: SampleFrame,
    edge: SampleFrame,
    before: (String, String),
}

struct Wave {
    editor: Rc<Editor>,
    position: ReadSignal<Vec<(SampleId, SampleFrame)>>,
    head: Option<SampleFrame>,
    name: String,
    shape: PcmShape,
    window: SampleRegion,
    state: State,
    bounds: RangeFields,
    saved: Option<SampleRegion>,
    initial: SampleRegion,
    selection: Option<SampleRegion>,
    repeat: Option<SampleRegion>,
    previewing_loop: bool,
    drag: Option<Drag>,
    navigation: Option<Navigation>,
    continuous: Option<navigation::Continuous>,
    size: Cell<Option<Size>>,
    children: Vec<Element>,
}

impl Wave {
    fn x(&self, frame: SampleFrame, w: f32) -> f32 {
        ((frame.as_u64() as f64 - self.window.start().as_u64() as f64)
            / self.window.length().as_u64() as f64
            * f64::from(w)) as f32
    }
    fn handle(&self, at: Point) -> Option<ResizeHandle> {
        let size = self.size.get()?;
        if at.y() < HEADER || at.y() > size.height() - RULER {
            return None;
        }
        let range = self.selection?;
        [
            (ResizeHandle::Left, range.start()),
            (ResizeHandle::Right, range.end()),
        ]
        .into_iter()
        .map(|(edge, f)| (edge, self.x(f, size.width())))
        .filter(|(_, x)| *x >= 0. && *x <= size.width() && (*x - at.x()).abs() <= 8.)
        .min_by(|(_, a), (_, b)| (a - at.x()).abs().total_cmp(&(b - at.x()).abs()))
        .map(|(edge, _)| edge)
    }
    fn restore(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(nav) = self.navigation.take() {
            cx.release_pointer();
            self.state.view(nav.before).map_err(app_error)?;
        }
        if let Some(drag) = self.drag.take() {
            cx.release_pointer();
            self.state.range.start.set(drag.before.0)?;
            self.state.range.end.set(drag.before.1)?;
        }
        Ok(())
    }
}

impl Component for Wave {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }
    fn reconcile(&mut self, mut next: Self) -> Option<Invalidation> {
        if self
            .state
            .window
            .read_only()
            .same_source(&next.state.window.read_only())
        {
            next.drag = self.drag.take();
            next.navigation = self.navigation.take();
            next.continuous = self.continuous.take();
        }
        *self = next;
        Some(Invalidation::Layout)
    }
    fn inspect(&self) -> ComponentDetails {
        let mut d = ComponentDetails {
            semantics: Some(
                pert_ui::Semantics::new(pert_ui::SemanticRole::Readout).name(self.name.clone()),
            ),
            ..Default::default()
        };
        if let Some(at) = self.head {
            d.properties.insert(
                "playhead".into(),
                InspectValue::Text(at.as_u64().to_string()),
            );
        }
        for (key, range) in [
            ("selection", self.selection),
            ("loop", self.repeat),
            ("window", Some(self.window)),
        ] {
            if let Some(r) = range {
                d.properties.insert(
                    key.into(),
                    InspectValue::Text(format!("{}..{}", r.start().as_u64(), r.end().as_u64())),
                );
            }
        }
        d
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.head = cx
            .read_paint(&self.position)?
            .iter()
            .copied()
            .find(|(id, _)| *id == self.state.id)
            .map(|(_, at)| at);
        self.window = cx.read_paint(&self.state.window.read_only())?.0;
        for range in [&self.state.range, &self.bounds] {
            cx.read_paint(&range.start.read_only())?;
            cx.read_paint(&range.end.read_only())?;
        }
        // Invalid drafts have no overlay and get an explicit in-plot diagnostic.
        self.selection = self.state.selected().ok();
        // A running preview keeps its original bounds even if the selection moves.
        let preview = cx
            .read_paint(&self.editor.playback.preview_loop())?
            .filter(|(id, _)| *id == self.state.id)
            .map(|(_, region)| region);
        self.previewing_loop = preview.is_some();
        self.repeat = preview.or_else(|| {
            self.bounds.read().ok().filter(|r| {
                self.initial.contains(*r) && (self.saved.is_some() || *r != self.initial)
            })
        });
        Ok(())
    }
    fn measure_limits(&self, _: &MeasureContext<'_>) -> Result<SizeLimits, RuntimeError> {
        // Keep the ruler and a usable selection surface even with many linked zones.
        Ok(SizeLimits::at_least(Size::new(0., HEADER + RULER + 48.)?))
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(480., 180.)?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(Some(size));
        let height = (size.height() - HEADER - RULER).max(0.);
        cx.place_clipped(
            1,
            Rect::new(
                -GUTTER,
                -GUTTER,
                size.width() + GUTTER * 2.,
                MAP + GUTTER * 2.,
            )?,
            Rect::new(0., 0., size.width(), MAP)?,
        )?;
        cx.place_clipped(
            0,
            Rect::new(
                -GUTTER,
                HEADER - GUTTER,
                size.width() + GUTTER * 2.,
                height + GUTTER * 2.,
            )?,
            Rect::new(0., HEADER, size.width(), height)?,
        )
    }
    fn paint(&self, _: &mut Painter) -> Result<(), DrawError> {
        Ok(())
    }
    fn paint_foreground(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.overlay(p)
    }
    fn input_reset(&mut self) {
        self.editor
            .typing
            .borrow_mut()
            .cancel(&self.editor.playback);
    }
    fn unmounted(&mut self) {
        self.input_reset();
    }
    fn focus_lost(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        self.editor.release_typing()
    }
    fn focusable(&self) -> bool {
        true
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        true
    }
    fn cursor(&self, at: Point) -> Option<CursorIcon> {
        if self.navigation.is_some() {
            Some(CursorIcon::Grabbing)
        } else if at.y() < MAP
            || self
                .size
                .get()
                .is_some_and(|s| at.y() >= s.height() - RULER)
        {
            Some(CursorIcon::Move)
        } else if self.drag.is_some() {
            Some(CursorIcon::ResizeHorizontal)
        } else {
            self.handle(at).map(ResizeHandle::cursor_icon)
        }
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        if let Err(err) = self.restore(cx) {
            eprintln!("Cannot restore waveform selection: {err}");
        }
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if (self.drag.is_none() && self.navigation.is_none()
            || event.transition == KeyTransition::Released)
            && self.editor.typing(event, keyboard)?
        {
            return Ok(InputOutcome::Handled);
        }
        if event.transition != KeyTransition::Released
            && self.drag.is_none()
            && self.navigation.is_none()
        {
            self.window = self.state.window.get()?.0;
            self.continuous = None;
            match keyboard.control_key(event) {
                KeyCode::Home => self.state.view(self.state.full).map_err(app_error)?,
                key @ (KeyCode::Equal | KeyCode::Minus) if cx.modifiers().primary() => self
                    .navigate(
                        self.window,
                        0.5,
                        0.,
                        if key == KeyCode::Equal { 2. } else { 0.5 },
                    )?,
                _ => return Ok(InputOutcome::Ignored),
            }
            return Ok(InputOutcome::Handled);
        }
        if (self.drag.is_some() || self.navigation.is_some())
            && event.transition != KeyTransition::Released
            && keyboard.control_key(event) == KeyCode::Escape
        {
            self.restore(cx)?;
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let (Some(size), Some(at)) = (self.size.get(), cx.to_local(event.position())) else {
            return Ok(InputOutcome::Ignored);
        };
        // Several input events can arrive before the next paint update.
        self.window = self.state.window.get()?.0;
        if self.drag.is_none() && self.navigate_pointer(cx, event, at, size)? {
            return Ok(InputOutcome::Handled);
        }
        let frame = SampleFrame::new(
            self.window.start().as_u64()
                + (f64::from((at.x() / size.width()).clamp(0., 1.))
                    * self.window.length().as_u64() as f64)
                    .round() as u64,
        );
        let release = matches!(event.kind(), PointerKind::Release(PointerButton::Primary));
        match event.kind() {
            PointerKind::Press(PointerButton::Primary)
                if at.y() >= HEADER && at.y() <= size.height() - RULER =>
            {
                cx.request_focus();
                cx.capture_pointer()?;
                self.selection = self.state.selected().ok();
                let (anchor, edge) = match (self.handle(at), self.selection) {
                    (Some(ResizeHandle::Left), Some(r)) => (r.end(), r.start()),
                    (Some(ResizeHandle::Right), Some(r)) => (r.start(), r.end()),
                    _ => (frame, frame),
                };
                self.drag = Some(Drag {
                    anchor,
                    pressed: frame,
                    edge,
                    before: (self.state.range.start.get()?, self.state.range.end.get()?),
                });
            }
            PointerKind::Move | PointerKind::Release(PointerButton::Primary)
                if !event.is_refresh() && self.drag.is_some() =>
            {
                if let Some(drag) = &self.drag {
                    let target = drag
                        .edge
                        .as_u64()
                        .saturating_add(frame.as_u64())
                        .saturating_sub(drag.pressed.as_u64());
                    let edge = if frame == self.window.start() || frame == self.window.end() {
                        frame
                    } else {
                        SampleFrame::new(
                            target.clamp(self.window.start().as_u64(), self.window.end().as_u64()),
                        )
                    };
                    if frame == drag.pressed || drag.anchor == edge {
                        self.state.range.start.set(drag.before.0.clone())?;
                        self.state.range.end.set(drag.before.1.clone())?;
                    } else {
                        self.state
                            .range
                            .start
                            .set(drag.anchor.min(edge).as_u64().to_string())?;
                        self.state
                            .range
                            .end
                            .set(drag.anchor.max(edge).as_u64().to_string())?;
                    }
                }
                if release {
                    cx.release_pointer();
                    self.drag = None;
                }
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        Ok(InputOutcome::Handled)
    }
}
