//! The two piano rolls have independent tables. Row keys survive sorting and edits.
mod rows;
use super::super::properties::{Field, NoteValue};
use super::*;
use crate::components::toolbar;
use pert_ui::{
    CellEdit, ChangeOrigin, CollectionFilter, IntegerInput, ListSelection, NumberFormat,
    NumberInputError, SelectionMode, Table, TableColumn, TableController, TableItems, TableSort,
    TableSource,
};
use rows::{Rows, compare, pitch_format, timing_format};

use perty_project::notes::Note;

const COLUMNS: [(&str, &str, u16, bool); 7] = [
    ("position", "Position", 114, true),
    ("pitch", "Pitch", 80, true),
    ("length", "Length", 90, true),
    ("velocity", "Velocity", 96, true),
    ("legato", "Legato", 88, false),
    ("glide", "Glide", 102, false),
    ("tick", "Tick", 104, true),
];

fn key(pattern: PatternId, id: NoteId) -> String {
    format!("p{}-n{}", pattern.as_u64(), id.as_u64())
}

#[derive(Clone)]
struct List {
    controller: TableController,
    owner: SongOwner,
    objects: crate::app::shell::objects::Browser,
    inspector: Inspector,
    message: Signal<String>,
}

impl List {
    fn editor(&self, edit: &mut CellEdit<'_>) -> Result<Element, RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let current = self.objects.current(Workspace::Patterns)?;
        let Some((pattern, note)) = snapshot
            .document()
            .data()
            .patterns
            .iter()
            .filter(|p| current == Some(Object::Pattern(p.id)))
            .find_map(|p| {
                p.notes
                    .iter()
                    .find(|n| key(p.id, n.id) == edit.row())
                    .map(|n| (p, n))
            })
        else {
            return Err(RuntimeError::Unmounted);
        };
        let id = note.id;
        let ticks = |n: u64| i64::try_from(n).map_err(pert_ui::ApplicationError::new);
        let snap = ticks(self.inspector.snap.get()?.as_u64())?;

        // A very long overhang must not prevent editing pitch or velocity.
        let start = note.start.as_u64();
        let length = note.duration.unwrap_or(TickSpan::new(1)).as_u64();
        let available = |used: u64| ticks(pattern.length.as_u64().saturating_sub(used));
        let last_start = if length > pattern.length.as_u64().saturating_sub(start) {
            available(1)?
        } else {
            available(length)?
        };
        let pattern = pattern.id;
        let (field, initial, min, max, step, format) = match edit.column() {
            "position" => (
                Field::Start,
                ticks(start)?,
                0,
                last_start,
                snap,
                Some(timing_format(true)),
            ),
            "tick" => (Field::Start, ticks(start)?, 0, last_start, 1, None),
            "length" => (
                Field::Length,
                ticks(length)?,
                1,
                available(start)?.max(ticks(length)?),
                snap,
                Some(timing_format(false)),
            ),
            "pitch" => (
                Field::Pitch,
                i64::from(note.pitch.as_u8()),
                0,
                127,
                1,
                Some(pitch_format()),
            ),
            "velocity" => {
                // UnitValue guarantees a finite level in 0..=1.
                let value =
                    (note.velocity.as_unit().as_normalized().as_f32() * 127.).round() as i64;
                (Field::Velocity, value, 0, 127, 1, None)
            }
            _ => return Err(RuntimeError::Unmounted),
        };
        let form = Form {
            owner: self.owner.clone(),
            inspector: self.inspector.clone(),
            objects: self.objects.clone(),
            revision: snapshot.revision(),
            message: self.message.clone(),
        };
        let session = edit.session().clone();
        let report = self.message.clone();
        let mut input = IntegerInput::new(edit.owner().signal(initial))
            .range(min, max)
            .map_err(pert_ui::ApplicationError::new)?
            .step(step)
            .map_err(pert_ui::ApplicationError::new)?
            .session(&session);
        if let Some(format) = format {
            input = input.format(format);
        }
        Ok(input
            .on_rejection(move |_, error| {
                report.set(error.map_or_else(String::new, |e| e.message().to_owned()))
            })
            .on_save(move |_, value| {
                if value == initial {
                    return Ok(());
                }
                if form.objects.current(Workspace::Patterns)? != Some(Object::Pattern(pattern)) {
                    return form
                        .message
                        .set("Pattern changed. Edit the current row again".into());
                }
                let poly = form.inspector.poly.get()?;
                form.save(|s| {
                    super::super::properties::changes(
                        s,
                        pattern,
                        &BTreeSet::from([id]),
                        field.parse_integer(value)?,
                        poly,
                    )
                })?;
                Ok(())
            })
            .key("note-cell-editor"))
    }

    fn select(&self, keys: &BTreeSet<String>) -> Result<(), RuntimeError> {
        let Some(Object::Pattern(id)) = self.objects.current(Workspace::Patterns)? else {
            return Ok(());
        };
        let snapshot = self.owner.borrow().core.snapshot();
        let Some(pattern) = snapshot
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == id)
        else {
            return Ok(());
        };
        let ids: BTreeSet<_> = pattern
            .notes
            .iter()
            .filter(|n| keys.contains(&key(id, n.id)))
            .map(|n| n.id)
            .collect();
        if ids.len() != keys.len() {
            return Ok(());
        }
        self.inspector.notes(id, &ids)
    }

    fn refresh(&self) -> Result<(), RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let sort = self.controller.sort().get()?;
        let mut rows = Rows::default();
        let message = if let Some(Object::Pattern(id)) =
            self.objects.current(Workspace::Patterns)?
            && let Some(p) = snapshot
                .document()
                .data()
                .patterns
                .iter()
                .find(|p| p.id == id)
        {
            rows.pattern = Some(id);
            rows.notes.clone_from(&p.notes);
            rows.notes.sort_by(|a, b| compare(a, b, sort.as_ref()));
            rows.editable = Bar::grid(&snapshot, id).is_ok();
            if p.notes.is_empty() {
                "No notes in this pattern".into()
            } else if !rows.editable {
                "Read only · unsupported piano roll".into()
            } else {
                String::new()
            }
        } else {
            "Choose a pattern".into()
        };
        self.message.set(message)?;
        self.controller.set_source(TableSource::new(rows))
    }
}

// Publish a replacement only after the project, pattern or sort changes. Keep
// the controller alive across edits to preserve widths, focus and scroll.
struct Panel {
    child: Option<Element>,
    list: List,
    open: ReadSignal<bool>,
    pattern: ReadSignal<Option<PatternId>>,
    source: Option<(ProjectRevision, Option<PatternId>, Option<TableSort>)>,
    refresh: bool,
    marked: Selection,
}
impl Component for Panel {
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, Rect::from_size(size))
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if !cx.read(&self.open)? {
            self.source = None;
            return Ok(());
        }
        let next = Some((
            cx.read(&self.list.objects.revision())?,
            cx.read(&self.pattern)?,
            cx.read(&self.list.controller.sort())?,
        ));
        let marked = cx.read(&self.list.inspector.selection.read_only())?;
        if self.source != next || self.marked != marked {
            self.refresh |= self.source != next;
            self.source = next;
            self.marked = marked;
            cx.notifier().request();
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        if std::mem::take(&mut self.refresh) {
            self.list.refresh()?;
        }
        let selection = self.list.controller.selection();
        let keys: BTreeSet<_> = self
            .marked
            .iter()
            .filter(|(p, _)| {
                self.source
                    .as_ref()
                    .is_some_and(|(_, id, _)| *id == Some(*p))
            })
            .flat_map(|(p, ids)| ids.iter().map(|id| key(*p, *id)))
            .collect();
        if *selection.selected().get()? != keys {
            let first = keys.first().cloned();
            selection.select(keys)?;
            selection.set_active(first.clone())?;
            if let Some(first) = first {
                if self.list.controller.active_column().get()?.is_none() {
                    self.list
                        .controller
                        .set_active_column(Some("pitch".into()))?;
                }
                // A filter can hide the row. Preserve the filter and the underlying selection.
                let _receipt = self.list.controller.reveal(first)?;
            }
        }
        Ok(())
    }
}

impl Inspector {
    pub(in crate::app::roll) fn note_list(
        &self,
        ui: &Runtime,
        session: &Session,
    ) -> Result<ToolWindow, RuntimeError> {
        let mut columns = Vec::new();
        for (id, name, width, edit) in COLUMNS {
            columns.push(
                TableColumn::new(id, name)
                    .width(Length::from(width))
                    .sortable(true)
                    .resizable(true)
                    .movable(true)
                    .editable(edit),
            );
        }
        let controller = TableController::new(
            ui,
            ListSelection::new(ui, SelectionMode::Multiple),
            columns,
            TableSource::new(Rows::default()),
        )?;
        let list = List {
            controller: controller.clone(),
            owner: session.owner.clone(),
            objects: session.nav.objects.clone(),
            inspector: self.clone(),
            message: ui.signal(String::new()),
        };
        let (sorting, selecting, editing) = (controller.clone(), list.clone(), list.clone());
        let table = Table::new(&controller, pert_ui::MetricRole::ControlHeight)?
            .cell_tab_stops(false)
            .on_sort(move |_, sort| sorting.set_sort(Some(sort.clone())))
            .on_selection_change(move |_, change| {
                if change.origin == ChangeOrigin::User
                    && change.previous_selected != change.selected
                {
                    selecting.select(&change.selected)?;
                }
                Ok(())
            })
            .cell_editor(move |edit| editing.editor(edit));
        let status = ReadSignal::combine(
            (&list.message.read_only(), &controller.filter_counts()),
            |(message, counts)| {
                if !message.is_empty() {
                    return message.clone();
                }
                let notes = if counts.total == 1 { "note" } else { "notes" };
                let count = if counts.shown == counts.total {
                    format!("{} {notes}", counts.total)
                } else {
                    format!("{} of {} {notes}", counts.shown, counts.total)
                };
                format!("{count} · Double-click or F2, then scroll")
            },
        )?;
        let filter = ui.signal(false);
        let filtered = CollectionFilter::new(ui, controller, table.key("note-table"))
            .offered(filter.read_only());
        let child = RegionLayout::new()
            .fixed()
            .center(filtered.key("note-filter"))
            .bottom(Label::new(status).key("note-list-status"))
            .key("note-list-body");
        let panel = Panel {
            child: Some(child),
            list,
            open: self.controller.expanded_binding(ui, "note-list")?,
            pattern: session.nav.objects.pattern()?,
            source: None,
            marked: None,
            refresh: false,
        };
        Ok(ToolWindow::new(
            "note-list",
            "Note List",
            Element::new("note-list-panel", panel),
        )
        .actions(toolbar::explained(
            "toggle-filter",
            pert_ui::Toggle::new(filter, "Filter"),
            "Show a filter row above the notes",
        ))
        .edge(ToolEdge::Right)
        .group(pert_ui::StripeGroup::End)
        .icon(session.nav.icons.note_list.clone())
        .extent(Length::new(348.)?))
    }
}
