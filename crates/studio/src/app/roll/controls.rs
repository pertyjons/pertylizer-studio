//! Shared pattern controls and time-aligned, noninteractive reference notes.
use super::*;
use crate::components::toolbar;
use pert_ui::Icon;
use perty_project::{
    authoring::operations::PatternProperties, identity::PlacementId, notes::NoteVelocity,
    sampling::UnitValue, timeline::Placement,
};

pub(super) struct Options {
    pub tracker: tracker::Settings,
    pub note: Signal<Option<NoteId>>,
    pub inspect: Signal<bool>,
    pub follow: Signal<bool>,
    pub snap: ReadSignal<TickSpan>,
    pub wide: ReadSignal<bool>,
    pub poly: ReadSignal<bool>,
    pub velocities: ReadSignal<bool>,
    pub ghosts: ReadSignal<bool>,
    pub reference: ReadSignal<Option<PlacementId>>,
}

/// The two ways to edit a pattern, with the current one lit.
fn editors(tracker: &Signal<bool>, prefix: &str) -> Result<Element, RuntimeError> {
    let choices = [
        pert_ui::Choice::new(false, "Piano Roll"),
        pert_ui::Choice::new(true, "Tracker"),
    ];
    let control = pert_ui::SegmentedControl::new(tracker.clone(), choices)
        .map_err(pert_ui::ApplicationError::new)?;
    Ok(toolbar::explained(
        &format!("{prefix}-editors"),
        control,
        "Edit the notes in a piano roll, or as rows in a tracker",
    ))
}

/// The steps that an editor can snap to.
pub(in crate::app) fn snaps() -> [pert_ui::Choice<TickSpan>; 13] {
    [
        (1, "1/1"),
        (2, "1/2"),
        (4, "1/4"),
        (6, "1/4T"),
        (8, "1/8"),
        (12, "1/8T"),
        (16, "1/16"),
        (24, "1/16T"),
        (32, "1/32"),
        (48, "1/32T"),
        (64, "1/64"),
        (96, "1/64T"),
        (3840, "Off"),
    ]
    .map(|(n, name)| pert_ui::Choice::new(TickSpan::new(phrase::BAR.as_u64() / n), name))
}

pub(super) fn tools(
    ui: &Runtime,
    session: &Session,
    selected: &ReadSignal<Option<PatternId>>,
    message: &Signal<String>,
    prefix: &str,
    inspector: &inspector::Inspector,
    bar: toolbar::Tools,
) -> Result<(toolbar::Tools, Options), RuntimeError> {
    let follow = ui.signal(false);
    // The roll below the arrangement is too low to give up a row from the start.
    let inspect = ui.signal(prefix != "embedded-roll");
    let snap = &inspector.snap;
    let poly = &inspector.poly;
    let ghosts = &inspector.ghosts.enabled;
    let wide = ui.signal(false);
    let velocities = ui.signal(false);

    let tracker = tracker::Settings::new(ui, inspector.tracker.clone());
    let icons = &session.nav.icons;
    let tools = &icons.tools;
    let switch = |key: &str, value, icon: &pert_ui::IconGlyph, help: &'static str| {
        toolbar::toggle(&format!("{prefix}-{key}"), value, icon.clone(), help)
    };
    let snapping = pert_ui::InlineSelect::new(ui, snap.clone(), snaps())
        .map_err(pert_ui::ApplicationError::new)?
        .label("Snap");
    let snapping = toolbar::explained(
        &format!("{prefix}-snap"),
        snapping,
        "Step that notes snap to when drawn, moved or resized",
    );
    let editing = [
        snapping,
        switch("poly", poly, &tools.polyphony, "Allow notes to overlap"),
        switch(
            "inspect",
            &inspect,
            &tools.note,
            "Edit the selected note's values as numbers",
        ),
    ];
    let showing = [
        switch("wide", &wide, &icons.piano, "Show all 128 keys"),
        switch(
            "velocities",
            &velocities,
            &tools.velocity,
            "Show note velocities below the grid",
        ),
        switch(
            "ghosts",
            ghosts,
            &tools.ghosts,
            "Show notes from other patterns behind these",
        ),
        switch(
            "map",
            &tracker.map,
            &tools.overview,
            "Show an overview of the pattern",
        ),
        switch(
            "follow",
            &follow,
            &tools.follow_playhead,
            "Scroll along with the playhead",
        ),
    ];
    let mut steps = Vec::new();
    for (add, icon, title, help, key) in [
        (
            false,
            Icon::Remove,
            "Remove bar",
            "Shorten the pattern by one bar",
            "shorten",
        ),
        (
            true,
            Icon::Add,
            "Add bar",
            "Extend the pattern by one bar",
            "extend",
        ),
    ] {
        let feedback = message.clone();
        let owner = session.owner.clone();
        let target = selected.clone();
        let key = format!("{prefix}-{key}");
        steps.push(toolbar::action(&key, icon, title, help, true, move |_| {
            let Some(id) = target.get()? else {
                return feedback.set("Choose a pattern".into());
            };
            let snapshot = owner.borrow().core.snapshot();
            let Some(p) = snapshot
                .document()
                .data()
                .patterns
                .iter()
                .find(|p| p.id == id)
            else {
                return feedback.set("Pattern removed".into());
            };
            let length = if add {
                p.length.as_u64().checked_add(phrase::BAR.as_u64())
            } else {
                p.length.as_u64().checked_sub(phrase::BAR.as_u64())
            };
            let Some(next) = length.filter(|n| *n > 0 && *n <= 4096 * phrase::BAR.as_u64()) else {
                return feedback.set("Pattern length outside the editor range".into());
            };
            if p.notes.iter().any(|n| {
                n.start
                    .as_u64()
                    .saturating_add(n.duration.map_or(1, TickSpan::as_u64))
                    > next
            }) {
                return feedback.set("Move notes inside the new length first".into());
            }
            let Ok(length) = perty_project::patterns::ClipLength::try_from(next) else {
                return feedback.set("Invalid pattern length".into());
            };
            let result = owner
                .borrow_mut()
                .apply(Op::Musical(MusicalEdit::SetPatternProperties {
                    pattern: PatternTarget::Existing(id),
                    properties: PatternProperties {
                        name: p.name.clone(),
                        description: p.description.clone(),
                        length,
                        note_graph: p.note_graph,
                    },
                }));
            feedback.set(result.err().map_or_else(String::new, |e| e.to_string()))
        }));
    }
    let owner = session.owner.clone();
    let length = ReadSignal::combine(
        (selected, &session.nav.objects.revision()),
        move |(id, _)| {
            let snapshot = owner.borrow().core.snapshot();
            let patterns = &snapshot.document().data().patterns;
            let Some(p) = patterns.iter().find(|p| Some(p.id) == *id) else {
                return "–".to_owned();
            };
            let bars = p.length.as_u64() as f64 / phrase::BAR.as_u64() as f64;
            format!(
                "{} bar{}",
                (bars * 100.).round() / 100.,
                if bars == 1. { "" } else { "s" }
            )
        },
    )?;
    let steps: [Element; 2] = steps
        .try_into()
        .map_err(|_| pert_ui::ApplicationError::from("Missing length buttons".to_owned()))?;
    let length = toolbar::stepper(
        &format!("{prefix}-length"),
        tools.bar_length.clone(),
        length,
        "99 bars",
        "Pattern length",
        steps,
    );
    Ok((
        bar.essential([editors(&tracker.enabled, prefix)?])
            .group(editing)
            .group(length)
            .group(showing),
        Options {
            tracker,
            inspect,
            note: ui.signal(None),
            follow,
            snap: snap.read_only(),
            wide: wide.read_only(),
            poly: poly.read_only(),
            velocities: velocities.read_only(),
            ghosts: ghosts.read_only(),
            reference: session.nav.objects.placement()?,
        },
    ))
}

pub(super) const MAX_GHOSTS: usize = 8192;

pub(super) fn ghosts(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    bar: &Bar,
    reference: Option<PlacementId>,
) -> Vec<Tone> {
    let data = snapshot.document().data();
    let placements = || {
        data.placements.iter().filter_map(|p| {
            if let Placement::Pattern(p) = p {
                Some(p)
            } else {
                None
            }
        })
    };
    let Some(anchor) = placements()
        .filter(|p| p.pattern == bar.id)
        .max_by_key(|p| Some(p.id) == reference)
    else {
        return vec![];
    };
    let origin = anchor.start.as_u64();
    let limit = origin.saturating_add(bar.length.as_u64());
    let mut notes = Vec::new();
    for p in placements().filter(|p| p.track != anchor.track && p.start.as_u64() < limit) {
        let Ok(other) = Bar::grid(snapshot, p.pattern) else {
            continue;
        };
        let end = p
            .start
            .as_u64()
            .saturating_add(p.length_override.unwrap_or(other.length).as_u64())
            .min(limit);
        let mut at = p.start.as_u64();
        if p.loop_mode == perty_project::timeline::LoopMode::Repeat {
            at += origin.saturating_sub(at) / other.length.as_u64() * other.length.as_u64();
        }
        while at < end && !other.notes.is_empty() {
            for (_, n) in &other.notes {
                let start = at.saturating_add(n.start.as_u64()).max(origin);
                let stop = at.saturating_add(n.end().as_u64()).min(end);
                if stop > start {
                    let pitch =
                        f32::from(n.pitch.as_u8()) + p.transpose.as_semitones().as_f32().round();
                    if (0. ..=127.).contains(&pitch)
                        && let Ok(pitch) = MidiNote::new(pitch as u8)
                    {
                        notes.push(Tone {
                            start: ClipTick::new(start - origin),
                            length: TickSpan::new(stop - start),
                            pitch,
                            ..*n
                        });
                        if notes.len() >= MAX_GHOSTS {
                            return notes;
                        }
                    }
                }
            }
            if p.loop_mode != perty_project::timeline::LoopMode::Repeat {
                break;
            }
            at = at.saturating_add(other.length.as_u64());
        }
    }
    notes
}

pub(super) const LANE: f32 = 54.;
pub(super) fn velocity(g: Geometry, at: Point) -> Result<NoteVelocity, RuntimeError> {
    let fraction = (g.body.y() + g.body.height() + LANE - at.y()) / LANE;
    Ok(NoteVelocity::new(
        UnitValue::try_from(fraction.clamp(0., 1.)).map_err(pert_ui::ApplicationError::new)?,
    ))
}

impl Roll {
    pub(super) fn velocity_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let local = cx.to_local(event.position());
        if let Some((note, _, g, revision)) = self.level {
            if self.grid.get() != Some(g) || local.is_none() {
                self.cancel_input(cx);
                return Ok(true);
            }
            if let Some(at) = local {
                let value = velocity(g, at)?;
                self.level = Some((note, value, g, revision));
                if event.kind() == PointerKind::Release(PointerButton::Primary) {
                    self.level = None;
                    cx.release_pointer();
                    if let Ok(bar) = &self.bar
                        && self.selected.get()? == Some(bar.id)
                        && self.owner.borrow().core.snapshot().revision() == revision
                        && let Some((_, tone)) = bar.notes.iter().find(|(id, _)| *id == note)
                    {
                        self.apply(Op::Musical(MusicalEdit::ReplaceNote {
                            pattern: PatternTarget::Existing(bar.id),
                            note,
                            draft: bar
                                .replacement(
                                    note,
                                    Tone {
                                        velocity: value,
                                        ..*tone
                                    },
                                )
                                .map_err(|e| crate::document::app_error(e.into()))?,
                        }))?;
                        self.publish_selection()?;
                    }
                }
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(true);
        }
        if self.lane
            && !self.grid.panning()
            && self.drag.is_none()
            && self.band.is_none()
            && self.key.is_none()
            && !event.is_outside()
            && event.kind() == PointerKind::Press(PointerButton::Primary)
            && let (Some(at), Some(g), Ok(bar)) = (local, self.grid.get(), &self.bar)
            && at.y() >= TOP + g.body.height()
            && at.x() >= LEFT
        {
            let tick = grid_tick(g, at);
            if let Some((id, _)) = bar
                .notes
                .iter()
                .filter(|(_, n)| n.start <= tick && tick < n.end())
                .max_by_key(|(id, _)| self.marked.contains(id))
            {
                // Pointer presses already focus the roll. Requesting focus again
                // scrolls the grid during a drag on a partially visible lane.
                cx.capture_pointer()?;
                self.marked = BTreeSet::from([*id]);
                self.level = Some((*id, velocity(g, at)?, g, self.revision.get()?));
                cx.invalidate(Invalidation::Paint);
            }
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn paint_lane(
        &self,
        p: &mut Painter,
        g: Geometry,
        bar: &Bar,
    ) -> Result<(), DrawError> {
        if !self.lane {
            return Ok(());
        }
        let y = TOP + g.body.height();
        p.text("Vel", None, pert_ui::TextStyle::Caption)?.paint(
            p,
            Point::new(4., y + 5.)?,
            p.color(ColorRole::OnSurface),
        )?;
        let lane = Rect::new(LEFT, y, g.body.width(), LANE)?;
        p.with_clip(lane, |p| -> Result<(), DrawError> {
            p.fill_rect(lane, p.color(ColorRole::SurfaceContainer));
            for selected in [false, true] {
                for (id, tone) in bar
                    .notes
                    .iter()
                    .filter(|(id, _)| self.marked.contains(id) == selected)
                {
                    let value = self
                        .level
                        .filter(|(note, _, _, _)| note == id)
                        .map_or(tone.velocity, |(_, v, _, _)| v);
                    let height = (LANE * value.as_unit().as_normalized().as_f32()).max(1.);
                    let x = g.x(step(tone.start));
                    let width = (g.x(step(tone.end())) - x - 2.).max(1.);
                    p.fill_rect(
                        Rect::new(x + 1., y + LANE - height, width, height)?,
                        p.color(if selected {
                            ColorRole::Secondary
                        } else {
                            ColorRole::Primary
                        }),
                    );
                }
            }
            Ok(())
        })
    }
}
fn grid_tick(g: Geometry, at: Point) -> ClipTick {
    ClipTick::new((g.column(at.x()) * STEP.as_u64() as f64).floor() as u64)
}

impl Roll {
    pub(super) fn playback(
        &mut self,
        cx: &mut UpdateContext,
        selected: Option<PatternId>,
        reference: Option<PlacementId>,
    ) -> Result<(), RuntimeError> {
        let local = cx.read_paint(&self.audition.loop_position())?;
        let song = cx.read_paint(&self.audition.position())?;
        self.playhead = local
            .filter(|(id, ..)| Some(*id) == selected)
            .map(|(.., tick)| tick)
            .or_else(|| {
                let now = song?.as_u64();
                let id = selected?;
                let snapshot = self.owner.borrow().core.snapshot();
                let data = snapshot.document().data();
                let length = data.patterns.iter().find(|p| p.id == id)?.length.as_u64();
                data.placements
                    .iter()
                    .filter_map(|p| {
                        let Placement::Pattern(p) = p else {
                            return None;
                        };
                        if p.pattern != id || length == 0 {
                            return None;
                        }
                        let delta = now.checked_sub(p.start.as_u64())?;
                        if delta >= p.length_override.map_or(length, TickSpan::as_u64)
                            || (p.loop_mode == perty_project::timeline::LoopMode::Clip
                                && delta >= length)
                        {
                            return None;
                        }
                        Some((Some(p.id) == reference, ClipTick::new(delta % length)))
                    })
                    .max_by_key(|(selected, _)| *selected)
                    .map(|(_, tick)| tick)
            });
        // Step entry already shows each key where it is written.
        let written = cx.read_paint(&self.options.tracker.step_entry())?
            && cx.read(&self.options.tracker.enabled.read_only())?;
        self.take = match &self.bar {
            Ok(bar) if Some(bar.id) == selected => self.audition.played_parts(
                cx,
                bar.id,
                TickSpan::new(bar.length.as_u64()),
                local.map(|(_, pass, tick)| (pass, tick)),
            )?,
            _ => Vec::new(),
        };
        self.take.retain(|part| part.recorded || !written);
        if cx.read_paint(&self.options.follow.read_only())?
            && cx.motion() != pert_ui::MotionPreference::Reduced
            && let Some(at) = self.playhead
            && self.drag.is_none()
            && self.band.is_none()
            && self.level.is_none()
            && !self.grid.panning()
        {
            if self.tracker.enabled {
                self.tracker.follow(at);
            } else {
                self.grid.reveal(step(at))?;
            }
        }
        Ok(())
    }
}
