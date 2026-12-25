//! `ui_input`: a short sequence that takes the same route as native input.
use super::{
    Code, RESULT, Refusal, Reply, encoded,
    inspect::{self, describe, find, select, visible},
    keys::{Key, modifiers},
    owner::Owner,
    request::{At, Button, Detail, Input, Mods, Press, STEPS, Step, TEXT},
};
use pert_ui::{
    ComponentInspection, KeyCode, Point, PointerButton, PointerEvent, PointerKind, PressTarget,
    Runtime, RuntimeError, Selector, WidgetId,
    host::{CommandKey, CommandKeyInput, HostIntegration, KeyAction},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The moves between a drag's press and its release.
const MOVES: u8 = 4;
/// The furthest one step may scroll, in logical pixels.
const SCROLL: f32 = 10_000.;

pub(super) fn run(owner: &mut Owner, ui: &mut Runtime, request: &Input) -> Reply {
    check_steps(&request.steps, &owner.held)?;
    // Everything the reply and the checks read must include earlier edits.
    settle(ui)?;
    let (target, seen) = owner.issued.resolve(ui, &request.target)?;
    if owner.app.revision()? != request.revision {
        return Err(Refusal::new(
            Code::StaleRevision,
            "The document changed. Inspect again",
        ));
    }
    let points = request.steps.iter().any(Step::points);
    if points && target.details.box_model.border_box != seen.bounds {
        return Err(Refusal::new(
            Code::StaleTarget,
            "The target moved. Inspect again",
        ));
    }
    let window = ui
        .native_windows()
        .into_iter()
        .find(|window| window.id() == target.window)
        .ok_or_else(|| Refusal::new(Code::StaleTarget, "The target's window closed"))?;
    ui.select_window(&window)?;
    let mut run = Run {
        target: target.id,
        owner,
        presses: Vec::new(),
        pressed: BTreeSet::new(),
    };
    if let Some(step) = request.steps.first() {
        run.check(ui, step)?;
    }
    // An edit cannot be taken back, so no later position may be impossible.
    for step in request.steps.iter().filter(|step| step.points()) {
        run.check(ui, step)?;
    }
    for (done, step) in request.steps.iter().enumerate() {
        if let Err(mut refusal) = run.step(ui, step) {
            refusal.details = Some(json!({
                "completed_steps": done,
                "revision": run.owner.app.revision()?,
            }));
            return Err(refusal);
        }
    }
    let presses = std::mem::take(&mut run.presses);
    let revision = owner.app.revision()?;
    let focused = select(ui, Selector::Focused)
        .into_iter()
        .find(|c| c.window == target.window);
    let main = ui.primary_window().id();
    let focused = focused.map(|component| {
        let mut item = describe(&component, Detail::Summary, main);
        item.insert("target".into(), owner.issued.issue(&component).into());
        Value::Object(item)
    });
    // Handles stand for new bounds only now that a reply will name them.
    let presses: Vec<_> = presses
        .into_iter()
        .map(|receiver| {
            receiver.map(|receiver| {
                json!({
                    "target": owner.issued.issue(&receiver),
                    "key": receiver.key,
                    "bounds": receiver.details.box_model.border_box.map(inspect::rect),
                })
            })
        })
        .collect();
    let held: Vec<_> = owner.held.iter().map(|code| format!("{code:?}")).collect();
    let mut body = json!({
        "revision": revision,
        "pressed": presses,
        "focused": null,
        "held": held,
        "truncated": false,
    });
    // The input has happened, so its reply must fit whatever has the focus.
    if let Some(mut focused) = focused {
        inspect::shorten(&mut focused, RESULT.saturating_sub(encoded(&body)));
        body["truncated"] = focused.get("shortened").is_some().into();
        body["focused"] = focused;
    }
    Ok(body)
}

impl Step {
    fn points(&self) -> bool {
        matches!(
            self,
            Self::Move { .. } | Self::Click { .. } | Self::Drag { .. } | Self::Scroll { .. }
        )
    }
}

fn invalid(message: impl Into<String>) -> Refusal {
    Refusal::new(Code::InvalidRequest, message)
}

/// Checks everything that does not depend on the interface, before any event.
fn check_steps(steps: &[Step], held: &BTreeSet<KeyCode>) -> Result<(), Refusal> {
    if steps.is_empty() || steps.len() > STEPS {
        return Err(invalid(format!("Give 1 to {STEPS} steps")));
    }
    let mut held = held.clone();
    for step in steps {
        match step {
            Step::Key { code, press, .. } => {
                let key = Key::parse(code)
                    .ok_or_else(|| invalid(format!("Unknown key code {code:?}")))?;
                let down = held.contains(&key.code);
                if down == matches!(press, Press::Tap | Press::Down) {
                    let state = if down { "already" } else { "not" };
                    return Err(invalid(format!("{code} is {state} held")));
                }
                match press {
                    Press::Down => {
                        held.insert(key.code);
                    }
                    Press::Up => {
                        held.remove(&key.code);
                    }
                    Press::Tap | Press::Repeat => {}
                }
            }
            Step::Text { text } => {
                if text.is_empty()
                    || text.chars().count() > TEXT
                    || text.chars().any(char::is_control)
                {
                    return Err(invalid(format!(
                        "Text needs 1 to {TEXT} characters and no control characters"
                    )));
                }
            }
            Step::Scroll { dx, dy, .. } => {
                if ![dx, dy].iter().all(|d| d.is_finite() && d.abs() <= SCROLL) {
                    return Err(invalid(format!("Scroll at most {SCROLL} pixels")));
                }
            }
            Step::Blur {} => held.clear(),
            Step::Move { .. } | Step::Click { .. } | Step::Drag { .. } => {}
        }
    }
    Ok(())
}

pub(super) fn settle(ui: &mut Runtime) -> Result<(), Refusal> {
    ui.flush_windows(ui.now())
        .map(drop)
        .map_err(|error| Refusal::new(Code::NotSettled, error.to_string()))
}

/// What a press at a point of the target's window would reach.
fn press_target(
    ui: &Runtime,
    target: &ComponentInspection,
    at: Point,
) -> Result<PressTarget, Refusal> {
    let window = ui
        .native_windows()
        .into_iter()
        .find(|window| window.id() == target.window)
        .ok_or_else(|| Refusal::new(Code::StaleTarget, "The target's window closed"))?;
    event(ui.press_target(&window, at))
}

/// Refuses a target behind an open modal dialog. The keyboard has no point to
/// ask about, but a dialog's backdrop fills the window up to its corner.
fn check_dialogs(ui: &Runtime, target: &ComponentInspection) -> Result<(), Refusal> {
    let corner = Point::new(0., 0.).map_err(|error| invalid(error.to_string()))?;
    match press_target(ui, target, corner)? {
        PressTarget::Blocked { surface, .. } if !related(ui, target, &surface)?.inside => {
            Err(blocked(ui, &surface))
        }
        _ => Ok(()),
    }
}

/// Refuses a point where something else would take a press on the target.
fn check_reach(ui: &Runtime, target: &ComponentInspection, at: Point) -> Result<(), Refusal> {
    match press_target(ui, target, at)? {
        PressTarget::Blocked { surface, .. } => Err(blocked(ui, &surface)),
        PressTarget::Dismisses(surface) => {
            let key = key(ui, &surface);
            Err(Refusal::new(
                Code::BlockedByDialog,
                format!("{key:?} is open, and a press here only closes it. Press Escape first"),
            ))
        }
        PressTarget::Component(receiver) => {
            let relation = related(ui, target, &receiver)?;
            if relation.inside || relation.around {
                return Ok(());
            }
            let key = key(ui, &receiver);
            Err(Refusal::new(
                Code::TargetUnavailable,
                format!("{key:?} covers the target at that point"),
            ))
        }
        // A held gesture keeps the pointer, and an empty place takes no press.
        _ => Ok(()),
    }
}

/// How the target relates to another component.
struct Relation {
    /// The target is the component or lies in it.
    inside: bool,
    /// The component lies in the target.
    around: bool,
}

fn related(
    ui: &Runtime,
    target: &ComponentInspection,
    other: &WidgetId,
) -> Result<Relation, Refusal> {
    let other = event(ui.inspection_id(other))?;
    let within = |from: u64, to: u64| {
        std::iter::successors(Some(from), |id| find(ui, *id)?.parent).any(|id| id == to)
    };
    Ok(Relation {
        inside: within(target.id, other),
        around: within(other, target.id),
    })
}

fn blocked(ui: &Runtime, surface: &WidgetId) -> Refusal {
    // The surface's own key is the toolkit's. Its owner has the dialog's name.
    let owner = ui
        .inspection_id(surface)
        .ok()
        .and_then(|id| find(ui, id)?.parent)
        .and_then(|id| find(ui, id))
        .map(|owner| owner.key)
        .unwrap_or_default();
    Refusal::new(
        Code::BlockedByDialog,
        format!("The open dialog {owner:?} is in front of the target"),
    )
}

/// The key of a component for a message, empty once it is unmounted.
fn key(ui: &Runtime, component: &WidgetId) -> String {
    ui.key(component).map(Into::into).unwrap_or_default()
}

struct Run<'a> {
    target: u64,
    owner: &'a mut Owner,
    /// Who received each press, or null when nothing did or it closed.
    presses: Vec<Option<ComponentInspection>>,
    /// Keys pressed by this request, which may move the focus before the release.
    pressed: BTreeSet<KeyCode>,
}

impl Run<'_> {
    fn component(&self, ui: &Runtime) -> Result<ComponentInspection, Refusal> {
        find(ui, self.target)
            .ok_or_else(|| Refusal::new(Code::TargetUnavailable, "The target closed"))
    }

    /// Checks one step against the interface without an event.
    fn check(&self, ui: &Runtime, step: &Step) -> Result<(), Refusal> {
        self.owner.connected()?;
        match step {
            Step::Move { at } | Step::Click { at, .. } | Step::Scroll { at, .. } => {
                self.point(ui, *at).map(drop)
            }
            Step::Drag { from, to } => {
                self.point(ui, *from)?;
                self.anywhere(ui, *to).map(drop)
            }
            Step::Blur {} => Ok(()),
            // A release can commit an edit, so one from an earlier request
            // needs the focus as much as a press does.
            Step::Key {
                press: Press::Up,
                code,
                ..
            } if Key::parse(code).is_some_and(|key| self.pressed.contains(&key.code)) => Ok(()),
            Step::Key { .. } | Step::Text { .. } => self.focused(ui),
        }
    }

    fn step(&mut self, ui: &mut Runtime, step: &Step) -> Result<(), Refusal> {
        self.check(ui, step)?;
        match step {
            Step::Move { at } => {
                let at = self.point(ui, *at)?;
                self.pointer(ui, at, PointerKind::Move)
            }
            Step::Click { at, button } => {
                let at = self.point(ui, *at)?;
                let button = match button {
                    Button::Primary => PointerButton::Primary,
                    Button::Secondary => PointerButton::Secondary,
                    Button::Middle => PointerButton::Middle,
                };
                self.pointer(ui, at, PointerKind::Move)?;
                self.press(ui, at, button)?;
                self.pointer(ui, at, PointerKind::Release(button))
            }
            Step::Drag { from, to } => {
                let from = self.point(ui, *from)?;
                let to = self.anywhere(ui, *to)?;
                self.pointer(ui, from, PointerKind::Move)?;
                self.press(ui, from, PointerButton::Primary)?;
                for step in 1..=MOVES {
                    let part = f32::from(step) / f32::from(MOVES);
                    let at = Point::new(
                        from.x() + (to.x() - from.x()) * part,
                        from.y() + (to.y() - from.y()) * part,
                    )
                    .map_err(|error| invalid(error.to_string()))?;
                    self.pointer(ui, at, PointerKind::Move)?;
                }
                self.pointer(ui, to, PointerKind::Release(PointerButton::Primary))
            }
            Step::Scroll { at, dx, dy } => {
                let at = self.point(ui, *at)?;
                let by = Point::new(*dx, *dy).map_err(|error| invalid(error.to_string()))?;
                self.pointer(ui, at, PointerKind::Scroll(by))
            }
            Step::Key {
                code,
                press,
                base,
                logical,
                with,
            } => {
                let key = Key::parse(code).ok_or_else(|| invalid("Unknown key code"))?;
                self.key(ui, key, *press, (*base, *logical), *with)
            }
            Step::Text { text } => {
                event(ui.text_input(text))?;
                settle(ui)
            }
            Step::Blur {} => {
                self.owner.held.clear();
                ui.clear_focus();
                settle(ui)
            }
        }
    }

    fn focused(&self, ui: &Runtime) -> Result<(), Refusal> {
        let target = self.component(ui)?;
        check_dialogs(ui, &target)?;
        let mut next = select(ui, Selector::Focused)
            .into_iter()
            .find(|c| c.window == target.window)
            .map(|c| c.id);
        // Without focus the window itself receives shortcuts.
        if next.is_none() && target.presentation_parent.is_none() {
            return Ok(());
        }
        while let Some(id) = next {
            if id == target.id {
                return Ok(());
            }
            next = find(ui, id).and_then(|c| c.parent);
        }
        Err(Refusal::new(
            Code::TargetUnavailable,
            "The target does not have keyboard focus. Click it first",
        ))
    }

    /// A point in the visible part of the target.
    fn point(&self, ui: &Runtime, at: Option<At>) -> Result<Point, Refusal> {
        let target = self.component(ui)?;
        let hidden = || Refusal::new(Code::TargetUnavailable, "That point is not visible");
        let [x, y, w, h] = visible(&target).ok_or_else(hidden)?;
        let Some(at) = at else {
            let centre = Point::new(x + w / 2., y + h / 2.).map_err(|_| hidden())?;
            check_reach(ui, &target, centre)?;
            return Ok(centre);
        };
        let point = self.anywhere(ui, at)?;
        let inside = (x..x + w).contains(&point.x()) && (y..y + h).contains(&point.y());
        if !inside {
            return Err(hidden());
        }
        check_reach(ui, &target, point)?;
        Ok(point)
    }

    /// A point given from the target's corner, anywhere in its window.
    fn anywhere(&self, ui: &Runtime, at: At) -> Result<Point, Refusal> {
        let [x, y, _, _] = self
            .component(ui)?
            .details
            .box_model
            .border_box
            .ok_or_else(|| Refusal::new(Code::TargetUnavailable, "The target has no bounds"))?;
        let point = Point::new(x + at.x, y + at.y).map_err(|error| invalid(error.to_string()))?;
        let window = ui.viewport();
        if (0. ..window.width()).contains(&point.x()) && (0. ..window.height()).contains(&point.y())
        {
            Ok(point)
        } else {
            Err(invalid("That point is outside the window"))
        }
    }

    fn pointer(&self, ui: &mut Runtime, at: Point, kind: PointerKind) -> Result<(), Refusal> {
        self.owner.connected()?;
        event(report_modifiers(ui))?;
        event(ui.pointer_input(PointerEvent::new(at, kind)))?;
        settle(ui)
    }

    /// Presses a button and records which component received it.
    fn press(&mut self, ui: &mut Runtime, at: Point, button: PointerButton) -> Result<(), Refusal> {
        self.owner.connected()?;
        event(report_modifiers(ui))?;
        // Asked before the press, which can close or move what receives it.
        let receiver = match press_target(ui, &self.component(ui)?, at)? {
            PressTarget::Component(id) | PressTarget::Captured(id) => {
                Some(event(ui.inspection_id(&id))?)
            }
            _ => None,
        };
        event(ui.pointer_input(PointerEvent::new(at, PointerKind::Press(button))))?;
        self.presses.push(receiver.and_then(|id| find(ui, id)));
        settle(ui)
    }

    fn key(
        &mut self,
        ui: &mut Runtime,
        key: Key,
        press: Press,
        layout: (Option<char>, Option<char>),
        with: Mods,
    ) -> Result<(), Refusal> {
        match press {
            Press::Down => self.send(ui, key, KeyAction::Press, layout),
            Press::Repeat => self.send(ui, key, KeyAction::Repeat, layout),
            Press::Up => self.send(ui, key, KeyAction::Release, layout),
            Press::Tap => {
                let around: Vec<_> = [
                    (with.shift, KeyCode::ShiftLeft, "ShiftLeft"),
                    (with.control, KeyCode::ControlLeft, "ControlLeft"),
                    (with.alt, KeyCode::AltLeft, "AltLeft"),
                ]
                .into_iter()
                .filter(|(wanted, code, _)| {
                    *wanted && *code != key.code && !self.owner.held.contains(code)
                })
                .filter_map(|(_, _, name)| Key::parse(name))
                .collect();
                for modifier in &around {
                    self.send(ui, *modifier, KeyAction::Press, (None, None))?;
                }
                self.send(ui, key, KeyAction::Press, layout)?;
                self.send(ui, key, KeyAction::Release, layout)?;
                for modifier in around.iter().rev() {
                    self.send(ui, *modifier, KeyAction::Release, (None, None))?;
                }
                Ok(())
            }
        }
    }

    /// Sends one transition as the native host does: commands first, then text.
    fn send(
        &mut self,
        ui: &mut Runtime,
        key: Key,
        action: KeyAction,
        (base, logical): (Option<char>, Option<char>),
    ) -> Result<(), Refusal> {
        self.owner.connected()?;
        let held = modifiers(ui.keyboard().pressed());
        let (base, logical) = key.identity(base, logical, held);
        // Control turns a key's text into a control character, except with Alt.
        let plain = !held.control || held.alt;
        let text = match logical {
            CommandKey::Character(c) if plain && !c.is_control() => Some(c),
            CommandKey::Named(KeyCode::Space) if plain => Some(' '),
            _ => None,
        };
        match action {
            // Recorded first, so a failed press is released as a cancellation.
            KeyAction::Press => {
                self.owner.fresh |= self.owner.held.is_empty();
                self.pressed.insert(key.code);
                self.owner.held.insert(key.code);
            }
            KeyAction::Release => {
                self.owner.held.remove(&key.code);
            }
            KeyAction::Repeat => {}
        }
        event(report_modifiers(ui))?;
        let dispatch = event(ui.command_key_input(CommandKeyInput {
            physical: key.code,
            action,
            base: Some(base),
            logical: Some(logical),
            has_text: text.is_some(),
            // As the native host: such text goes before command chords.
            composing: held.control && held.alt && text.is_some(),
        }))?;
        event(report_modifiers(ui))?;
        if action != KeyAction::Release
            && dispatch.deliver_text
            && let Some(text) = text
        {
            event(ui.text_input(text.encode_utf8(&mut [0; 4])))?;
        }
        settle(ui)
    }
}

/// Reports the held modifiers as a window system does. Its last report, which
/// says nothing about this input, would otherwise decide.
pub(super) fn report_modifiers(ui: &mut Runtime) -> Result<(), RuntimeError> {
    let held = modifiers(ui.keyboard().pressed());
    ui.native_modifiers(held)
}

fn event<T>(result: Result<T, RuntimeError>) -> Result<T, Refusal> {
    result.map_err(|error| Refusal::new(Code::InputFailed, error.to_string()))
}
