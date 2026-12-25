//! Reference choices are view-local and never enter the project.
use super::*;
use crate::components::toolbar;
use pert_ui::{Choice, InlineInteger, Select, StripeGroup, Toggle};

#[derive(Clone)]
pub(in crate::app::roll) struct Ghosts {
    pub(in crate::app::roll) enabled: Signal<bool>,
    pub(in crate::app::roll) source: Signal<Option<PatternId>>,
    pub(in crate::app::roll) color: Signal<ColorRole>,
    pub(in crate::app::roll) opacity: Signal<i64>,
}

impl Ghosts {
    pub(super) fn new(ui: &Runtime) -> Self {
        Self {
            enabled: ui.signal(false),
            source: ui.signal(None),
            color: ui.signal(ColorRole::OnSurface),
            opacity: ui.signal(20),
        }
    }
}

impl Inspector {
    pub(in crate::app::roll) fn ghost_window(
        &self,
        ui: &Runtime,
        session: &Session,
    ) -> Result<ToolWindow, RuntimeError> {
        let settings = &self.ghosts;
        let owner = session.owner.clone();
        let objects = &session.nav.objects;
        let open = self.controller.expanded_binding(ui, "ghost-notes")?;
        let source = settings.source.clone();
        let watch = ReadSignal::combine(
            (&open, &objects.revision(), &objects.pattern()?),
            |(open, r, p)| open.then_some((*r, *p)),
        )?;
        let selector = Dynamic::new(watch, move |ui, state| {
            let Some((_, pattern)) = state else {
                return Label::new("").key("closed");
            };
            let snapshot = owner.borrow().core.snapshot();
            let current = match source.get() {
                Ok(id) => id,
                Err(e) => return Label::new(e.to_string()).key("error"),
            };
            let mut options = vec![Choice::new(None, "Other tracks")];
            for p in &snapshot.document().data().patterns {
                if Some(p.id) != *pattern && p.length.as_u64() <= phrase::BAR.as_u64() * 4096 {
                    options.push(Choice::new(
                        Some(p.id),
                        format!("P{} · {}", p.id.as_u64(), p.name),
                    ));
                } else if current == Some(p.id) {
                    options.push(Choice::new(Some(p.id), "Unavailable reference"));
                }
            }
            if let Some(id) = current
                && !snapshot
                    .document()
                    .data()
                    .patterns
                    .iter()
                    .any(|p| p.id == id)
            {
                options.push(Choice::new(Some(id), "Removed pattern"));
            }
            match Select::new(ui, source.clone(), options) {
                Ok(s) => toolbar::explained("ghost-source", s, "Pattern to show behind this one"),
                Err(e) => Label::new(e.to_string()).key("error"),
            }
        });
        let colors = Select::new(
            ui,
            settings.color.clone(),
            [
                Choice::new(ColorRole::OnSurface, "Neutral"),
                Choice::new(ColorRole::Primary, "Primary"),
                Choice::new(ColorRole::Secondary, "Secondary"),
                Choice::new(ColorRole::Info, "Info"),
                Choice::new(ColorRole::Success, "Success"),
                Choice::new(ColorRole::Warning, "Warning"),
            ],
        )
        .map_err(pert_ui::ApplicationError::new)?;
        let opacity = InlineInteger::new(settings.opacity.clone())
            .range(0, 100)
            .map_err(pert_ui::ApplicationError::new)?;
        let body = Column::new([
            toolbar::explained(
                "show-ghosts",
                Toggle::new(settings.enabled.clone(), "Show ghost notes"),
                "Show notes from other patterns behind the pattern",
            ),
            grid([
                Property::new("reference", "Source", selector.key("source-choice")),
                Property::new(
                    "color",
                    "Color",
                    toolbar::explained("ghost-color", colors, "Color of the ghost notes"),
                ),
                Property::new("opacity", "Opacity %", opacity.key("ghost-opacity")),
            ]),
        ])
        .align(pert_ui::Align::Stretch)
        .key("ghost-options");
        Ok(ToolWindow::new(
            "ghost-notes",
            "Ghost Notes",
            ScrollArea::new(body).key("ghost-scroll"),
        )
        .edge(ToolEdge::Right)
        .group(StripeGroup::End)
        .icon(Icon::Visibility)
        .extent(Length::new(348.)?))
    }

    pub(in crate::app::roll) fn occurrences(
        &self,
        ui: &Runtime,
        session: &Session,
    ) -> Result<ToolWindow, RuntimeError> {
        let open = self.controller.expanded_binding(ui, "occurrences")?;
        let objects = &session.nav.objects;
        let nav = session.nav.clone();
        let owner = session.owner.clone();
        let watch = ReadSignal::combine(
            (&open, &objects.revision(), &objects.pattern()?),
            |(open, r, p)| if *open { p.map(|id| (*r, id)) } else { None },
        )?;
        let list = Dynamic::new(watch, move |_, state| {
            let Some((_, id)) = state else {
                return crate::components::panels::inspector::empty("Choose a pattern.");
            };
            let snapshot = owner.borrow().core.snapshot();
            let data = snapshot.document().data();
            let mut clips: Vec<_> = objects::clips(data).filter(|p| p.pattern == *id).collect();
            clips.sort_by_key(|p| (p.start, p.track, p.id));
            if clips.is_empty() {
                return Label::new("Unused pattern").key("unused");
            }
            let rows = clips.into_iter().map(|p| {
                let name = objects::track(data, p.track).map_or_else(
                    |_| format!("Track {}", p.track.as_u64()),
                    |t| t.metadata.name.clone(),
                );
                let pid = p.id;
                let label = format!(
                    "{} · {name}",
                    notes::position(ClipTick::new(p.start.as_u64()))
                );
                let nav = nav.clone();
                toolbar::explained(
                    &format!("occurrence-{}", pid.as_u64()),
                    Button::new(label, move |cx| {
                        if nav.objects.select(Object::Placement(pid))?.is_none() {
                            return nav.status.set("Clip removed".into());
                        }
                        nav.objects.jump.set(Some(pid))?;
                        nav.open(Editor::Preview(Workspace::Arrangement))(cx)
                    }),
                    "Show this clip in Arrangement",
                )
            });
            Column::new(rows)
                .align(pert_ui::Align::Stretch)
                .key("occurrence-list")
        });
        Ok(ToolWindow::new(
            "occurrences",
            "Occurrences",
            ScrollArea::new(list.key("occurrence-rows")).key("occurrence-scroll"),
        )
        .edge(ToolEdge::Right)
        .group(StripeGroup::End)
        .icon(Icon::Link)
        .extent(Length::new(348.)?))
    }
}
