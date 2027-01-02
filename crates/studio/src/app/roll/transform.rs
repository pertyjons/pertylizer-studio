//! A workspace-local visual draft. Only Apply writes to the source pattern.
mod math;
use super::*;
use crate::components::status::Message;
use crate::components::toolbar;
use crate::document::Error;
use math::{Settings, Tool};
use pert_ui::{
    Choice, Dynamic, Icon, InlineInteger, Property, PropertyGrid, Select, StateOwner, ToolEdge,
    ToolWindow, Tooltip,
};
use perty_project::authoring::operations::AtomicEdit;
use std::{collections::BTreeMap, rc::Rc};

type Changes = BTreeMap<NoteId, Tone>;

#[derive(PartialEq)]
pub(super) struct Draft {
    revision: ProjectRevision,
    pattern: PatternId,
    poly: bool,
    ids: Rc<BTreeSet<NoteId>>,
    changes: Changes,
    pub(super) velocity: bool,
}

#[derive(Clone)]
pub(in crate::app) struct Transform {
    pub(super) open: ReadSignal<bool>,
    selection: Signal<Selection>,
    /// The selected notes are of several patterns, which cannot be transformed together.
    pub(super) several: Signal<bool>,
    pub(super) draft: Signal<Option<Rc<Draft>>>,
    status: crate::console::EditorStatus,
}

impl Transform {
    pub(super) fn new(
        ui: &Runtime,
        status: crate::console::EditorStatus,
        open: ReadSignal<bool>,
        selection: Signal<Selection>,
    ) -> Self {
        Self {
            open,
            selection,
            several: ui.signal(false),
            draft: ui.signal(None),
            status,
        }
    }

    pub(in crate::app) fn escape(&self) -> Result<bool, RuntimeError> {
        if self.draft.get()?.is_none() {
            return Ok(false);
        }
        self.cancel()?;
        Ok(true)
    }

    pub(in crate::app) fn cancel(&self) -> Result<(), RuntimeError> {
        self.draft.set(None)?;
        self.status.set(Message::default())
    }

    fn preview(&self, owner: &SongOwner, poly: bool, settings: Settings) -> Result<(), Error> {
        let (pattern, ids) = self.selection.get()?.ok_or("Select notes first")?;
        let snapshot = owner.borrow().core.snapshot();
        let mut bar = Bar::grid(&snapshot, pattern)?;
        bar.poly |= poly;
        let changes = settings.changes(&bar, &ids)?;
        self.status.set(Message::info(format!(
            "Preview · {} changed · Esc to cancel",
            changes.len()
        )))?;
        self.draft.set(Some(Rc::new(Draft {
            revision: snapshot.revision(),
            pattern,
            poly,
            ids,
            changes,
            velocity: settings.shows_velocity(),
        })))?;
        Ok(())
    }

    fn apply(
        &self,
        owner: &SongOwner,
        poly: bool,
        current: Option<PatternId>,
    ) -> Result<(), Error> {
        let draft = self.draft.get()?.ok_or("Preview first")?;
        let snapshot = owner.borrow().core.snapshot();
        if snapshot.revision() != draft.revision
            || current != Some(draft.pattern)
            || poly != draft.poly
            || self
                .selection
                .get()?
                .as_ref()
                .is_none_or(|(p, ids)| *p != draft.pattern || ids != &draft.ids)
        {
            return Err("Selection changed. Preview again".into());
        }
        let bar = Bar::grid(&snapshot, draft.pattern)?;
        let ops = draft
            .changes
            .iter()
            .map(|(&note, &tone)| {
                Ok(Op::Musical(MusicalEdit::ReplaceNote {
                    pattern: PatternTarget::Existing(draft.pattern),
                    note,
                    draft: bar.replacement(note, tone)?,
                }))
            })
            .collect::<Result<Vec<_>, crate::document::Error>>()?;
        owner.borrow_mut().apply_all(AtomicEdit::new(ops))
    }

    pub(super) fn window(
        &self,
        ui: &Runtime,
        session: &Session,
        poly: &Signal<bool>,
        editor: &panels::Editor,
    ) -> Result<ToolWindow, RuntimeError> {
        let tool = ui.signal(Tool::Quantize);
        let state = self.clone();
        let selector = Select::new(
            ui,
            tool.clone(),
            [
                Choice::new(Tool::Quantize, "Quantize"),
                Choice::new(Tool::Humanize, "Humanize"),
                Choice::new(Tool::Transpose, "Transpose"),
                Choice::new(Tool::Reverse, "Reverse"),
                Choice::new(Tool::Stretch, "Time stretch"),
                Choice::new(Tool::Velocity, "Velocity"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?
        .on_change(move |_, _| state.cancel());
        let state = self.clone();
        let owner = session.owner.clone();
        let poly = poly.clone();
        let selected = session.nav.objects.pattern()?;
        let ready = match editor {
            panels::Editor::Patterns { .. } => self.selection.read_only().map(Option::is_some)?,
            panels::Editor::Arrangement { roll: expanded, .. } => {
                ReadSignal::combine((&self.selection.read_only(), expanded), |(s, open)| {
                    s.is_some() && *open
                })?
            }
        };
        let summary = ReadSignal::combine(
            (
                &self.selection.read_only(),
                &ready,
                &self.several.read_only(),
            ),
            |(s, ready, several)| match s {
                Some((pattern, ids)) if *ready => {
                    format!("P{} · {} selected · all uses", pattern.as_u64(), ids.len())
                }
                _ if *several => "Select notes of one pattern at a time".into(),
                _ => "Select notes in the Piano Roll".into(),
            },
        )?;
        let form = Dynamic::new(tool.read_only(), move |cx, &tool| {
            state
                .form(cx, tool, &owner, &poly, &selected, &ready)
                .unwrap_or_else(|e| Label::new(e.to_string()).key("error"))
        });
        let content = Column::new([
            Label::new(summary).key("transform-selection"),
            Tooltip::new(
                selector.key("transform-tool").with_label("Operation"),
                "How to change the selected notes",
            )
            .key("transform-tool-help"),
            form.key("transform-fields"),
        ])
        .align(pert_ui::Align::Stretch)
        .gap(8)
        .key("transform-content");
        Ok(ToolWindow::new(
            "transform",
            "Transform",
            Element::new(
                "transform-panel",
                Panel {
                    transform: self.clone(),
                    child: Some(
                        ScrollArea::new(
                            pert_ui::Container::new(content)
                                .padding(crate::components::panels::INSET)
                                .key("inset"),
                        )
                        .key("transform-scroll"),
                    ),
                },
            ),
        )
        .edge(ToolEdge::Right)
        .icon(Icon::Tune)
        .extent(Length::new(348.)?))
    }

    fn form(
        &self,
        ui: &impl StateOwner,
        tool: Tool,
        owner: &SongOwner,
        poly: &Signal<bool>,
        selected: &ReadSignal<Option<PatternId>>,
        ready: &ReadSignal<bool>,
    ) -> Result<Element, Error> {
        let mut rows = Vec::new();
        let grid = ui.signal(STEP);
        if tool == Tool::Quantize {
            let state = self.clone();
            let choices = [4, 8, 12, 16, 24, 32, 64]
                .map(|d| Choice::new(TickSpan::new(phrase::BAR.as_u64() / d), format!("1/{d}")));
            let control =
                Select::new(ui, grid.clone(), choices)?.on_change(move |_, _| state.cancel());
            rows.push(Property::new(
                "grid",
                "Grid",
                Tooltip::new(
                    control.key("transform-grid").with_label("Grid"),
                    "Step that notes move towards",
                )
                .key("transform-grid-help"),
            ));
        }
        let mut fields = Vec::new();
        for (index, &(label, min, max, initial)) in tool.fields().iter().enumerate() {
            let signal = ui.signal(initial);
            let state = self.clone();
            let input = InlineInteger::new(signal.clone())
                .range(min, max)?
                .on_save(move |_, _| state.cancel());
            rows.push(Property::new(
                format!("input-{index}"),
                label,
                input.key(format!("transform-{index}")),
            ));
            fields.push(signal);
        }
        let mut body = Vec::new();
        if !rows.is_empty() {
            body.push(PropertyGrid::new(rows).key("transform-properties"));
        }
        let hint = match tool {
            Tool::Quantize => "Swing delays alternate grid lines.",
            Tool::Humanize => "Change seed for a new variation.",
            Tool::Transpose => "Octaves and semitones add up.",
            Tool::Reverse => "Mirror timing across the selection.",
            Tool::Stretch => "Scale from the first onset.",
            Tool::Velocity => "Ramp by onset. Levels stop at 0 and 127.",
        };
        // The message replaces the hint, so nothing moves when it comes or goes.
        let status = self.status.read_only().map(move |message| {
            if message.is_empty() {
                hint.to_owned()
            } else {
                message.to_string()
            }
        })?;
        body.push(
            Label::new(status)
                .overflow(pert_ui::TextOverflow::Ellipsis)
                .key("transform-status"),
        );
        let state = self.clone();
        let source = owner.clone();
        let mode = poly.clone();
        let preview = Button::new("Preview", move |_| {
            state.cancel()?;
            let mut values = [0; 4];
            for (slot, field) in values.iter_mut().zip(&fields) {
                *slot = field.get()?;
            }
            let poly = mode.get()?;
            if let Err(e) = Settings::new(tool, grid.get()?, values)
                .and_then(|settings| state.preview(&source, poly, settings))
            {
                state.status.set(Message::error(e))?;
            }
            Ok(())
        })
        .enabled(ready.clone());
        let active = ReadSignal::combine((&self.draft.read_only(), ready), |(draft, ready)| {
            *ready && draft.is_some()
        })?;
        let state = self.clone();
        let source = owner.clone();
        let poly = poly.clone();
        let selected = selected.clone();
        let apply = Button::new("Apply", move |_| {
            let result = state.apply(&source, poly.get()?, selected.get()?);
            state.cancel()?;
            state
                .status
                .set(result.map_or_else(Message::error, |()| Message::info("Applied")))
        })
        .enabled(active.clone());
        let state = self.clone();
        let cancel = Button::new("Cancel", move |_| state.cancel()).enabled(active);
        body.push(
            Row::new([
                toolbar::explained(
                    "transform-preview",
                    preview,
                    "Show the result in the editor without changing the pattern",
                ),
                toolbar::explained("transform-apply", apply, "Change the pattern as previewed"),
                toolbar::explained("transform-cancel", cancel, "Remove the preview"),
            ])
            .gap(6)
            .key("actions"),
        );
        Ok(Column::new(body)
            .align(pert_ui::Align::Stretch)
            .gap(8)
            .key(format!("{tool:?}")))
    }
}

impl Draft {
    /// Whether it was made for these notes as they are now.
    pub(super) fn fits(
        &self,
        revision: ProjectRevision,
        poly: bool,
        ids: &BTreeSet<NoteId>,
    ) -> bool {
        self.revision == revision && self.poly == poly && *self.ids == *ids
    }

    pub(super) fn pattern(&self) -> PatternId {
        self.pattern
    }

    pub(super) fn render(&self, bar: &mut Bar, originals: &mut Vec<Tone>) {
        for (id, tone) in &mut bar.notes {
            if let Some(next) = self.changes.get(id) {
                originals.push(*tone);
                *tone = *next;
            }
        }
        bar.notes.sort_by_key(|(_, n)| n.start);
    }
}

impl Roll {
    pub(super) fn read_draft(
        &self,
        cx: &mut UpdateContext,
        revision: ProjectRevision,
        selected: Option<PatternId>,
        poly: bool,
    ) -> Result<Option<Rc<Draft>>, RuntimeError> {
        let state = &self.inspector.transform;
        let open = cx.read(&state.open)?;
        let draft = cx.read(&state.draft.read_only())?;
        if draft.as_ref().is_some_and(|d| {
            !open || Some(d.pattern) != selected || !d.fits(revision, poly, &self.marked)
        }) {
            cx.notifier().request();
            return Ok(None);
        }
        Ok(draft)
    }

    pub(super) fn sync_transform(&self) -> Result<(), RuntimeError> {
        let state = &self.inspector.transform;
        self.inspector
            .mark(self.bar.as_ref().ok().map(|b| b.id), &self.marked)?;
        if state.draft.get()?.is_some() && self.cache.as_ref().is_none_or(|i| i.draft.is_none()) {
            state.cancel()?;
        }
        Ok(())
    }
}

// Handle Escape before ToolWindow redirects focus to the center editor.
struct Panel {
    transform: Transform,
    child: Option<Element>,
}
impl Component for Panel {
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, Rect::from_size(size))
    }
    fn keyboard_event(
        &mut self,
        _: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition == KeyTransition::Pressed
            && keyboard.control_key(event) == KeyCode::Escape
            && self.transform.escape()?
        {
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }
}
