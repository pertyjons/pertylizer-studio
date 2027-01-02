//! Local panel state belongs to each tab. Both browsers select the same source pattern.
pub(in crate::app) mod source;
use super::*;
use crate::components::panels;
use crate::components::status::Message;
use pert_ui::{Dynamic, EdgeMode, ToolEdge, ToolWindow, ToolWindowLayout};
use perty_project::timeline::Placement;
use source::{BrowserRow, Item, Transfer};
use std::collections::BTreeMap;

/// `lists` come above the instruments at the left edge.
pub(in crate::app) fn layout(
    ui: &Runtime,
    session: &Session,
    inspector: &inspector::Inspector,
    message: &Signal<Message>,
    center: Element,
    editor: &Editor,
    lists: impl IntoIterator<Item = ToolWindow>,
) -> Result<ToolWindowLayout, RuntimeError> {
    let controller = &inspector.controller;
    let window = inspector.window(ui, session, message)?;
    let selection = inspector.clone();
    let prefix = editor.prefix();
    let draggable = matches!(editor, Editor::Arrangement { .. });
    let objects = session.nav.objects.clone();
    let owner = session.owner.clone();
    let status = session.nav.status.clone();
    let selected = objects.pattern()?;
    let open = controller.expanded_binding(ui, "pattern-browser")?;
    let source = ReadSignal::combine(
        (&open, &objects.revision(), &selected),
        |(open, revision, id)| open.then_some((*revision, *id)),
    )?;
    let list = Dynamic::new(source, move |_, state| {
        let Some((revision, current)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        if data.patterns.is_empty() {
            return Label::new("Create a bar in Patterns").key("empty");
        }
        let mut uses = BTreeMap::new();
        for placement in &data.placements {
            if let Placement::Pattern(p) = placement {
                *uses.entry(p.pattern).or_insert(0usize) += 1;
            }
        }
        let rows = data.patterns.iter().map(|pattern| {
            let id = pattern.id;
            let name = format!("P{} · {}", id.as_u64(), pattern.name);
            let count = uses.get(&id).copied().unwrap_or_default();
            let length = pattern.length.as_u64();
            let duration = if length.is_multiple_of(phrase::BAR.as_u64()) {
                match length / phrase::BAR.as_u64() {
                    1 => "1 bar".to_owned(),
                    bars => format!("{bars} bars"),
                }
            } else {
                format!("{length} ticks")
            };
            let browser = objects.clone();
            let selection = selection.clone();
            let feedback = status.clone();
            let usage = if count == 0 {
                "Unused".to_owned()
            } else {
                format!("Used ×{count}")
            };
            BrowserRow {
                transfer: draggable.then_some(Transfer {
                    item: Item::Pattern(id),
                    revision: *revision,
                }),
                help: format!("{name} · {duration} · {usage}"),
                name,
                usage: Some(format!("{duration}  ×{count}")),
                selected: *current == Some(id),
            }
            .build(format!("{prefix}-pattern-{}", id.as_u64()), move || {
                if browser.select(Object::Pattern(id))?.is_none() {
                    return feedback.set("Pattern removed".into());
                }
                selection.pattern(id)
            })
        });
        Column::new(rows)
            .gap(1)
            .align(pert_ui::Align::Stretch)
            .key("patterns")
    });
    let maximized = inspector.maximized.clone();
    let layout = panels::editor(center, controller, &session.nav.icons)
        .detachable(false)
        .on_change(move |_, change| {
            if change.kind == pert_ui::ToolWindowChangeKind::Maximization {
                maximized.set(change.maximized)?;
            }
            Ok(())
        })
        .edge(ToolEdge::Bottom, EdgeMode::Stripe)
        .window(window)
        .window(inspector.occurrences(ui, session)?)
        .window(inspector.ghost_window(ui, session)?)
        .window(inspector.note_list(ui, session)?)
        .window(
            inspector
                .transform
                .window(ui, session, &inspector.poly, editor)?,
        )
        .window(
            session
                .recorder
                .window(controller, matches!(editor, Editor::Patterns { .. }))?,
        )
        .window(
            panels::browser(
                "pattern-browser",
                "Patterns",
                ScrollArea::new(list.key("pattern-list")).key("pattern-scroll"),
                session.nav.icons.tools.pattern.clone(),
            )
            .actions(remove_pattern(session, message, prefix)?)
            .expanded(true),
        );
    Ok((lists.into_iter())
        .fold(layout, ToolWindowLayout::window)
        .window(instruments(ui, session, message, controller, editor)?))
}

/// The list's own button, which is in reach in both editors at any window size.
fn remove_pattern(
    session: &Session,
    message: &Signal<Message>,
    prefix: &str,
) -> Result<Element, RuntimeError> {
    let selected = session.nav.objects.pattern()?;
    let enabled = selected.map(Option::is_some)?;
    let (views, feedback) = (session.views(), message.clone());
    let remove = move |cx: &mut EventContext| {
        let Some(id) = selected.get()? else {
            return feedback.set("Select a pattern first".into());
        };
        let (views, feedback) = (views.clone(), feedback.clone());
        cx.defer(move |ui| {
            let result = crate::app::removal::pattern(&views.snapshot(), id)
                .and_then(|ops| Ok(views.apply(ui, ops)?));
            feedback.set(result.err().unwrap_or_default())
        })?;
        Ok(())
    };
    Ok(crate::components::toolbar::action(
        &format!("{prefix}-remove-pattern"),
        pert_ui::Icon::Delete,
        "Remove pattern",
        "Remove the selected pattern from the project. Clips that play it have to go first",
        enabled,
        remove,
    ))
}

fn instruments(
    ui: &Runtime,
    session: &Session,
    message: &Signal<Message>,
    controller: &pert_ui::ToolWindowController,
    editor: &Editor,
) -> Result<ToolWindow, RuntimeError> {
    let prefix = editor.prefix();
    let draggable = matches!(editor, Editor::Arrangement { .. });
    let context = session.instruments.clone();
    let open = controller.expanded_binding(ui, "instrument-browser")?;
    let choose = session.choose_instrument();
    let data = ReadSignal::combine(
        (
            &open,
            &session.nav.objects.revision(),
            &context.names(),
            &context.chosen(),
        ),
        |(open, revision, names, chosen)| open.then(|| (*revision, names.clone(), *chosen)),
    )?;
    let list = Dynamic::new(data, move |_, state| {
        let Some((revision, names, current)) = state else {
            return Label::new("").key("closed");
        };
        if names.is_empty() {
            return Label::new("No instruments").key("empty");
        }
        let rows = names.iter().map(|(&id, name)| {
            let choose = choose.clone();
            BrowserRow {
                transfer: draggable.then_some(Transfer {
                    item: Item::Instrument(id),
                    revision: *revision,
                }),
                help: format!("Instrument {} · {name}", id.as_u64()),
                name: format!("{} · {name}", id.as_u64()),
                usage: None,
                selected: *current == Some(id),
            }
            .build(format!("{prefix}-instrument-{}", id.as_u64()), move || {
                choose(id)
            })
        });
        Column::new(rows)
            .gap(1)
            .align(pert_ui::Align::Stretch)
            .key("instruments")
    });
    Ok(panels::browser(
        "instrument-browser",
        "Instruments",
        ScrollArea::new(list.key("instrument-list")).key("instrument-scroll"),
        session.nav.icons.piano.clone(),
    )
    .actions(crate::app::patch::remove_instrument(
        &session.projection,
        message,
        &format!("{prefix}-remove-instrument"),
    )?)
    .group(pert_ui::StripeGroup::End))
}

pub(in crate::app) enum Editor {
    Patterns {
        curves: ReadSignal<bool>,
    },
    Arrangement {
        roll: ReadSignal<bool>,
        mini: ReadSignal<bool>,
        /// Whether the timeline has a row for the tempo.
        tempo: ReadSignal<bool>,
        curves: ReadSignal<bool>,
    },
}

impl Editor {
    fn prefix(&self) -> &'static str {
        match self {
            Self::Patterns { .. } => "patterns",
            Self::Arrangement { .. } => "arrangement",
        }
    }
}

struct EditorSpace {
    child: Option<Element>,
    editor: Editor,
    roll_open: bool,
    mini_open: bool,
    tempo_shown: bool,
    curves_open: bool,
    inspector: ReadSignal<bool>,
    inspecting: bool,
    maximized: ReadSignal<bool>,
    /// Whether a panel hides everything else in the editor.
    filled: bool,
    transform: transform::Transform,
}

impl Component for EditorSpace {
    fn deliver_notifications(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        self.transform.cancel()
    }
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let inspecting = cx.read(&self.inspector)?;
        if self.inspecting != inspecting {
            self.inspecting = inspecting;
            cx.request_layout();
        }
        let filled = cx.read(&self.maximized)?;
        if self.filled != filled {
            self.filled = filled;
            cx.request_layout();
        }
        let (Editor::Patterns { curves } | Editor::Arrangement { curves, .. }) = &self.editor;
        let open = cx.read(curves)?;
        if self.curves_open != open {
            self.curves_open = open;
            cx.request_layout();
        }
        if let Editor::Arrangement {
            roll, mini, tempo, ..
        } = &self.editor
        {
            let shown = cx.read(tempo)?;
            if self.tempo_shown != shown {
                self.tempo_shown = shown;
                cx.request_layout();
            }
            let opened = cx.read(mini)?;
            if self.mini_open != opened {
                self.mini_open = opened;
                cx.request_layout();
            }
            let open = cx.read(roll)?;
            if self.roll_open != open {
                if !open {
                    cx.notifier().request();
                }
                self.roll_open = open;
                cx.request_layout();
            }
        }
        Ok(())
    }

    fn measure_limits(&self, cx: &MeasureContext<'_>) -> Result<SizeLimits, RuntimeError> {
        if self.filled {
            return Ok(SizeLimits::at_least(Size::new(GRID_WIDTH + 1., 0.)?));
        }
        // Keep both stripes and the browser reachable without starving the grid.
        let stripes = 2. * cx.metric(pert_ui::MetricRole::ControlHeight);
        let width = match self.editor {
            Editor::Patterns { .. } => GRID_WIDTH + 1. + f32::from(panels::BROWSER_WIDTH),
            Editor::Arrangement { .. } => crate::app::arrangement::TIMELINE_WIDTH + 80.,
        };
        let details = if self.inspecting { 400. } else { 0. };
        Ok(SizeLimits::at_least(Size::new(
            width + stripes + details,
            0.,
        )?))
    }

    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        use pert_ui::MetricRole;
        let row = cx.metric(MetricRole::ControlHeight);
        let gap = cx.metric(MetricRole::ItemGap);
        let bar = row + 2. * cx.metric(MetricRole::ControlPaddingY);
        // Panel title, tools with their edges, the line below the curve, and the divider.
        let automation =
            2. * row + bar + gap + crate::app::curves::HEIGHT + cx.metric(MetricRole::ResizeWidth);
        let height = match self.editor {
            Editor::Patterns { .. } if self.filled => automation,
            // The tracker or the numeric note editor can add a row.
            Editor::Patterns { .. } => {
                let notes = row + GRID_HEIGHT + controls::LANE;
                if self.curves_open {
                    notes.max(row + view::DOCKED_HEIGHT + automation)
                } else {
                    notes
                }
            }
            Editor::Arrangement { .. } => {
                let mut height = 0.;
                if !self.filled {
                    // The bottom stripe comes below the timeline.
                    height += row + crate::app::arrangement::TIMELINE_HEIGHT;
                    if self.tempo_shown {
                        height += crate::app::arrangement::tempo::ROW;
                    }
                }
                if self.roll_open {
                    // Panel title, grid tools, a row that the tracker or the
                    // numeric note editor can add, and the divider.
                    height +=
                        2. * row + bar + gap + GRID_HEIGHT + cx.metric(MetricRole::ResizeWidth);
                } else if self.curves_open {
                    height += automation;
                } else if self.mini_open {
                    height += crate::app::mixer::mini::HEIGHT;
                }
                height
            }
        };
        Ok(Size::new(space.width().unwrap_or_default(), height)?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, Rect::from_size(size))
    }
}

pub(in crate::app) fn viewport(
    content: Element,
    editor: Editor,
    key: &str,
    details: ReadSignal<bool>,
    inspector: &inspector::Inspector,
) -> Element {
    ScrollArea::new(Element::new(
        "editor-minimum",
        EditorSpace {
            child: Some(content),
            editor,
            roll_open: false,
            mini_open: false,
            tempo_shown: false,
            curves_open: false,
            inspector: details,
            inspecting: false,
            maximized: inspector.maximized.read_only(),
            filled: false,
            transform: inspector.transform.clone(),
        },
    ))
    .axes(pert_ui::ScrollAxes::Both)
    .key(key)
}

pub(in crate::app) fn toolbar(row: Element, key: &str) -> Element {
    ScrollArea::new(row)
        .axes(pert_ui::ScrollAxes::Horizontal)
        .key(key)
}
