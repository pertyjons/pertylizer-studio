//! A row selects on click and cancels activation when a drag starts.
use super::*;
use perty_project::identity::InstrumentId;

#[derive(Clone, Copy)]
pub(in crate::app) enum Item {
    Pattern(PatternId),
    Instrument(InstrumentId),
}

#[derive(Clone, Copy)]
pub(in crate::app) struct Transfer {
    pub item: Item,
    pub revision: ProjectRevision,
}

pub(in crate::app) struct BrowserRow {
    /// What a drag carries. Without it the row only selects.
    pub transfer: Option<Transfer>,
    pub name: String,
    pub help: String,
    pub usage: Option<String>,
    pub selected: bool,
}

impl BrowserRow {
    pub fn build(
        self,
        key: String,
        activate: impl Fn() -> Result<(), RuntimeError> + 'static,
    ) -> Element {
        let selected = self.selected;
        let mut title = Label::new(self.name.clone()).overflow(pert_ui::TextOverflow::Ellipsis);
        if selected {
            title = title
                .color_role(ColorRole::OnSelection)
                .weight(pert_ui::FontWeight::BOLD);
        }
        let mut labels = vec![title.key("name")];
        if let Some(usage) = self.usage {
            labels.push(
                Label::new(usage)
                    .style(TextStyle::Caption)
                    .color_role(if selected {
                        ColorRole::OnSelection
                    } else {
                        ColorRole::Muted
                    })
                    .overflow(pert_ui::TextOverflow::Ellipsis)
                    .key("usage"),
            );
        }
        let mut help = self.help.clone();
        if let Some(transfer) = self.transfer {
            labels.push(
                Label::new("≡")
                    .color_role(if selected {
                        ColorRole::OnSelection
                    } else {
                        ColorRole::OnSurface
                    })
                    .key("grip"),
            );
            help.push_str(match transfer.item {
                Item::Pattern(_) => " · Drag onto an empty bar in Arrangement",
                Item::Instrument(_) => " · Drag onto a track header in Arrangement",
            });
        }
        let select = Element::new(
            "select",
            Select {
                labels,
                selected,
                name: help.clone(),
                preview: self.name,
                transfer: self.transfer,
                armed: None,
                activate: Box::new(activate),
                input: pert_ui::ActivationState::new(),
            },
        );
        let mut panel = Container::new(pert_ui::Tooltip::new(select, help).key("help"));
        if selected {
            panel = panel.background_role(ColorRole::Selection);
        }
        panel.key(key)
    }
}

struct Select {
    labels: Vec<Element>,
    selected: bool,
    name: String,
    preview: String,
    transfer: Option<Transfer>,
    armed: Option<(Point, Transfer)>,
    activate: Box<dyn Fn() -> Result<(), RuntimeError>>,
    input: pert_ui::ActivationState,
}

impl Component for Select {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.labels)
    }
    fn reconcile(&mut self, next: Self) -> Option<Invalidation> {
        self.selected = next.selected;
        self.name = next.name;
        self.activate = next.activate;
        self.preview = next.preview;
        // Only future presses use the new transfer. The active press stays in armed.
        self.transfer = next.transfer;
        Some(Invalidation::Layout)
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.input.set_focused(cx.focused());
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(
            space.width().unwrap_or_default(),
            cx.metric(pert_ui::MetricRole::ControlHeight),
        )?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let inset = 4_f32.min(size.width() / 2.);
        let mut left = inset;
        let mut count = cx.len();
        if self.transfer.is_some() {
            count -= 1;
            let grip = cx.measure(count, Constraints::new(None, None)?)?;
            let width = grip.width().min(size.width() - 2. * inset);
            cx.place(
                count,
                Rect::new(
                    left,
                    (size.height() - grip.height()) / 2.,
                    width,
                    grip.height(),
                )?,
            )?;
            left = (left + width + 10.).min(size.width() - inset);
        }
        let available = size.width() - inset - left;
        let mut width = available;
        if count == 2 {
            let usage = cx.measure(1, Constraints::new(None, None)?)?;
            // Leave room for the name when the browser is narrowed.
            let w = if usage.width() + 64. <= available {
                usage.width()
            } else {
                0.
            };
            cx.place(
                1,
                Rect::new(
                    left + available - w,
                    (size.height() - usage.height()) / 2.,
                    w,
                    usage.height(),
                )?,
            )?;
            if w > 0. {
                width -= w + 4.;
            }
        }
        let title = cx.measure(0, Constraints::new(Some(width), None)?)?;
        cx.place(
            0,
            Rect::new(
                left,
                (size.height() - title.height()) / 2.,
                width,
                title.height(),
            )?,
        )
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        true
    }
    fn cursor(&self, _: Point) -> Option<CursorIcon> {
        self.transfer.map(|_| CursorIcon::Move)
    }
    fn focusable(&self) -> bool {
        true
    }
    fn hover_changed(&mut self, cx: &mut EventContext, hovered: bool) {
        self.input.set_hovered(hovered);
        cx.invalidate(Invalidation::Paint);
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.input.pointer(cx, event)? {
            (self.activate)()?;
        }
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) if !self.input.key_armed() => {
                self.armed = self.transfer.map(|payload| (event.position(), payload));
            }
            PointerKind::Release(PointerButton::Primary) => self.armed = None,
            PointerKind::Move => {
                let Some((start, payload)) = self.armed else {
                    return Ok(pert_ui::ActivationState::pointer_outcome(event.kind()));
                };
                if event.position().distance(start) < DRAG_THRESHOLD {
                    return Ok(InputOutcome::Handled);
                }
                self.armed = None;
                self.input.cancel();
                cx.invalidate(Invalidation::Paint);
                let operations = match payload.item {
                    Item::Pattern(_) => DropOperations::LINK | DropOperations::COPY,
                    Item::Instrument(_) => DropOperations::LINK,
                };
                cx.start_drag(
                    DragPayload::new(payload),
                    operations,
                    DragPreview::element(
                        Container::new(Label::new(self.preview.clone()).key("name"))
                            .padding(6)
                            .background_role(ColorRole::SurfaceContainer)
                            .key("preview"),
                    )
                    .hot_spot(Point::new(8., 8.)?),
                )?;
            }
            _ => {}
        }
        Ok(pert_ui::ActivationState::pointer_outcome(event.kind()))
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keys: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        let control = keys.control_key(event);
        let outcome = self.input.key_outcome(control, cx.modifiers());
        if self.input.keyboard(cx, event, control) {
            (self.activate)()?;
        }
        if !self.input.pressed() {
            self.armed = None;
        }
        Ok(outcome)
    }
    fn input_reset(&mut self) {
        self.armed = None;
        self.input.reset();
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.input_reset();
        cx.release_pointer();
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let rect = Rect::from_size(p.size());
        if self.input.hovered() || self.input.pressed() {
            p.fill_rect(
                rect,
                p.color(if self.selected {
                    ColorRole::SelectionFocused
                } else {
                    ColorRole::SurfaceHover
                }),
            );
        }
        if self.input.focused() {
            p.focus_ring(rect, Shape::RECTANGLE)?;
        }
        Ok(())
    }
    fn inspect(&self) -> ComponentDetails {
        use pert_ui::{SemanticAction, SemanticRole, Semantics};
        let mut details = ComponentDetails::default();
        details.validation.interactive = true;
        let mut semantics = Semantics::new(SemanticRole::Button)
            .name(self.name.clone())
            .enabled_actions([SemanticAction::Activate]);
        if self.selected {
            semantics = semantics.description("Selected");
        }
        details.semantics = Some(semantics);
        details
    }
}
