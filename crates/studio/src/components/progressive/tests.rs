use super::*;
use pert_ui::{KeyAction, PointerButton, Runtime};

const PRESS: PointerKind = PointerKind::Press(PointerButton::Primary);
const RELEASE: PointerKind = PointerKind::Release(PointerButton::Primary);

type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The scale of the dial that is tested.
fn scale() -> Result<LogScale, &'static str> {
    LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")
}

#[test]
fn every_decade_takes_an_equal_share_of_the_turn() -> Result<(), String> {
    let scale = scale()?;
    for (value, position) in [(0.01, 0.0), (0.1, 0.2), (1.0, 0.4), (100.0, 0.8)] {
        assert!((scale.position(value) - position).abs() < 1e-6, "{value}");
    }
    // The warm part begins at 20 Hz, about two thirds of the turn.
    assert!((scale.warm() - 0.660_206).abs() < 1e-5, "{}", scale.warm());
    // Values off the scale keep a place on its extension; zero rests at the start.
    assert!(scale.position(5000.0) > 1.0);
    assert!(scale.position(0.001) < 0.0);
    assert_eq!(scale.position(0.0), 0.0);
    assert!(LogScale::new(0.0, 1.0, 0.5).is_none());
    assert!(LogScale::new(1.0, 1.0, 1.0).is_none());
    assert!(LogScale::new(1.0, 10.0, 20.0).is_none());
    Ok(())
}

#[test]
fn read_only_parameter_stays_focusable_and_refuses_edits() -> Checked {
    use pert_ui::{
        Element, KeyCode, Viewport,
        parameter::{ParameterId, ParameterSpec},
        testing::Driver,
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?.read_only();
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let knob = ProgressiveKnob::new(parameter, scale()?);
    let root = ui.mount_tree(Element::new("rate", knob))?;
    let mut driver = Driver::new(&mut ui);
    driver.settle()?;
    driver.click(&root)?;
    assert_eq!(driver.runtime().focused(), Some(root.clone()));
    let semantics = driver.semantics(&root)?;
    assert!(semantics.read_only);
    assert!(!semantics.disabled);
    driver.key(KeyCode::ArrowUp)?;
    driver.settle()?;
    assert_eq!(
        driver.semantics(&root)?.value,
        Some(SemanticValue::Number {
            value: 1.0,
            minimum: Some(0.0),
            maximum: Some(InspectValue::decimal(f32::MAX)),
        })
    );
    Ok(())
}

/// A tool names a value, and gets that one or none.
#[test]
fn an_exact_number_is_set_or_refused_whole() -> Checked {
    use pert_ui::{
        Viewport,
        parameter::{ParameterId, ParameterSpec},
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let scale = scale()?;
    let knob = ProgressiveKnob::new(parameter.clone(), scale);
    let root = ui.mount_tree(Element::new("rate", knob))?;
    ui.flush(std::time::Duration::ZERO)?;
    let base = || -> Result<f32, RuntimeError> { Ok(parameter.snapshot().get()?.base) };
    // Beyond the scale too, as when it is typed.
    for number in [0.8, -0.0, 5000.0, 5000.0] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Set);
        assert_eq!(InspectValue::decimal(base()?), number);
        assert!(base()?.is_sign_positive());
    }
    // The last would round to zero.
    for number in [-1.0, 1e39, -1e-60] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Refused);
        assert_eq!(base()?, 5000.0);
    }
    // A gesture in progress goes on.
    let centre = ui.bounds(&root)?.ok_or("bounds")?.center();
    ui.pointer_input(PointerEvent::new(centre, PRESS))?;
    assert_eq!(ui.set_number(&root, 1.0)?, SetNumberOutcome::Unavailable);
    ui.pointer_input(PointerEvent::new(centre, RELEASE))?;
    assert_eq!(ui.set_number(&root, 1.0)?, SetNumberOutcome::Set);
    assert_eq!(base()?, 1.0);
    // A bound is both the number that is stored and the decimal that is shown.
    let spec = ParameterSpec::new("Rate", 0.01, 0.8, 0.5)?;
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 2, "rate")?, spec)?;
    let bounded = ui.mount_tree(Element::new(
        "bounded",
        ProgressiveKnob::new(parameter, scale),
    ))?;
    for number in [f64::from(0.01_f32), 0.8, f64::from(0.8_f32), 0.01] {
        assert_eq!(ui.set_number(&bounded, number)?, SetNumberOutcome::Set);
    }
    for number in [0.0099, 0.8001] {
        assert_eq!(ui.set_number(&bounded, number)?, SetNumberOutcome::Refused);
    }
    Ok(())
}

/// What lies behind the controls, and counts the keys that they leave to it.
struct Behind {
    controls: Option<Element>,
    keys: std::rc::Rc<std::cell::Cell<u32>>,
}

impl Component for Behind {
    fn take_children(&mut self) -> Vec<Element> {
        self.controls.take().into_iter().collect()
    }
    fn retain_initial_children(&self) -> bool {
        true
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(200.0, 400.0)?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, Rect::from_size(size))
    }
    fn keyboard_event(
        &mut self,
        _: &mut EventContext,
        _: KeyEvent,
        _: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.keys.set(self.keys.get() + 1);
        Ok(InputOutcome::Ignored)
    }
}

/// The dial and pert-ui's knob, both from 0.01 to 1000 and both at `start`.
struct Pair {
    ui: Runtime,
    both: [(Parameter<f32>, WidgetId); 2],
    hosts: [pert_ui::parameter::ParameterHost<f32>; 2],
    left: std::rc::Rc<std::cell::Cell<u32>>,
}

impl Pair {
    fn new(start: f32) -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(pert_ui::Viewport::new(200.0, 400.0, 1.0)?)?;
        let id = |key| pert_ui::parameter::ParameterId::new(1, 1, key);
        let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
        let (dial, dial_host) = ui.parameter(id("dial")?, spec)?;
        let spec = ParameterSpec::new("Rate", 0.01_f32.min(start), 1000.0_f32.max(start), 1.0)?
            .with_mapping(pert_ui::ParameterMapping::Logarithmic)?;
        let (knob, knob_host) = ui.parameter(id("knob")?, spec)?;
        let left = std::rc::Rc::new(std::cell::Cell::new(0));
        let both = pert_ui::Column::new([
            Element::new("dial", ProgressiveKnob::new(dial.clone(), scale()?)),
            Element::new("knob", pert_ui_extras::Knob::new(knob.clone())),
        ]);
        let behind = Behind {
            controls: Some(Element::new("both", both)),
            keys: left.clone(),
        };
        let root = ui.mount_tree(Element::new("behind", behind))?;
        ui.flush(std::time::Duration::ZERO)?;
        let children = ui.children(&ui.children(&root)?[0])?;
        let mut pair = Self {
            ui,
            both: [(dial, children[0].clone()), (knob, children[1].clone())],
            hosts: [dial_host, knob_host],
            left,
        };
        for (_, id) in &pair.both {
            assert_eq!(pair.ui.set_number(id, start.into())?, SetNumberOutcome::Set);
        }
        Ok(pair)
    }

    fn values(&self) -> Result<[f32; 2], RuntimeError> {
        let [dial, knob] = &self.both;
        let shown = |one: &Parameter<f32>| -> Result<f32, RuntimeError> {
            Ok(*one.snapshot().get()?.preview_or_base())
        };
        Ok([shown(&dial.0)?, shown(&knob.0)?])
    }

    /// A pointer event on the dial or the knob, so many pixels above its middle.
    fn pointer(&mut self, which: usize, above: f32, kind: PointerKind) -> Checked<f32> {
        let id = &self.both[which].1;
        let center = self.ui.bounds(id)?.ok_or("bounds")?.center();
        let at = Point::new(center.x(), center.y() - above)?;
        self.ui.pointer_input(PointerEvent::new(at, kind))?;
        if kind == RELEASE {
            // What is read below is then the value that was saved.
            assert!(self.both[which].0.snapshot().get()?.edit_source.is_none());
        }
        Ok(self.values()?[which])
    }

    fn key(&mut self, code: KeyCode, shift: bool) -> Checked<[f32; 2]> {
        for (_, id) in &self.both {
            self.ui.focus(id)?;
            if shift {
                self.ui.key_input(KeyCode::ShiftLeft, KeyAction::Press)?;
            }
            for action in [KeyAction::Press, KeyAction::Release] {
                self.ui.key_input(code, action)?;
            }
            if shift {
                self.ui.key_input(KeyCode::ShiftLeft, KeyAction::Release)?;
            }
        }
        Ok(self.values()?)
    }
}

/// The scale of the dial is its own, but it is turned as pert-ui's knob is.
#[test]
fn keys_reach_the_values_of_the_standard_knob() -> Checked {
    for start in [0.8, 1.0, 2.04, 999.5] {
        for shift in [false, true] {
            let mut pair = Pair::new(start)?;
            for key in [
                KeyCode::ArrowUp,
                KeyCode::PageUp,
                KeyCode::ArrowUp,
                KeyCode::PageDown,
                KeyCode::ArrowDown,
                KeyCode::End,
                KeyCode::ArrowUp,
                KeyCode::ArrowDown,
                KeyCode::Home,
                KeyCode::ArrowDown,
                KeyCode::ArrowUp,
                KeyCode::Backspace,
            ] {
                let [dial, knob] = pair.key(key, shift)?;
                assert_eq!(dial, knob, "{start} {shift} {key:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_drag_reaches_the_values_of_the_standard_knob() -> Checked {
    for start in [0.8, 2.04, 999.5] {
        let mut pair = Pair::new(start)?;
        let mut paths = Vec::new();
        for which in [0, 1] {
            pair.pointer(which, 0.0, PRESS)?;
            let (mut path, mut above) = (vec![start], 0.0);
            // Up, on with Shift, on without it, and down again.
            for (step, shift) in [(1.0, false), (1.0, true), (1.0, false), (-1.0, false)] {
                let action = if shift {
                    KeyAction::Press
                } else {
                    KeyAction::Release
                };
                pair.ui.key_input(KeyCode::ShiftLeft, action)?;
                for _ in 0..5 {
                    above += step;
                    path.push(pair.pointer(which, above, PointerKind::Move)?);
                }
            }
            path.push(pair.pointer(which, above, RELEASE)?);
            paths.push(path);
        }
        assert_eq!(paths[0], paths[1], "{start}");
        let (up, down) = (&paths[0][..=15], &paths[0][15..]);
        assert!(up.is_sorted() && down.is_sorted_by(|a, b| a >= b));
        assert!(up[15] > start && down[6] < up[15]);
    }
    Ok(())
}

/// The ends stay exact and every step leads on, wherever a typed value lies.
#[test]
fn a_gesture_from_beyond_the_scale_goes_on_from_there() -> Checked {
    for start in [
        0.0,
        1e-40,
        0.001,
        1000.0_f32.next_down(),
        5000.123,
        f32::MAX,
    ] {
        for shift in [false, true] {
            let mut pair = Pair::new(start.max(1e-40))?;
            for (key, up) in [(KeyCode::ArrowUp, true), (KeyCode::ArrowDown, false)] {
                pair.ui.set_number(&pair.both[0].1, start.into())?;
                let [value, _] = pair.key(key, shift)?;
                // A start beyond the scale is where the way ends on that side.
                let stays = if up { start > 1000.0 } else { start < 0.01 };
                assert_eq!(value == start, stays, "{start} {value}");
                assert!(value == start || (value > start) == up, "{start} {value}");
            }
            for (key, end) in [(KeyCode::Home, 0.01), (KeyCode::End, 1000.0)] {
                pair.ui.set_number(&pair.both[0].1, start.into())?;
                assert_eq!(pair.key(key, shift)?[0], end, "{start}");
            }
        }
    }
    Ok(())
}

/// A zoomed canvas gives each pixel a smaller share of the turn, and finer values.
#[test]
fn a_drag_tells_its_own_pixels_apart() -> Checked {
    let within = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
    let travel = scale()?.travel(2.0, &within)?;
    let mut values = Vec::new();
    for pixel in [PIXEL, PIXEL / 2.0] {
        let (_, value) = travel.drag(travel.position(2.0)?, pixel, pixel)?;
        values.push(value);
    }
    assert_eq!(values, [2.1, 2.06]);
    Ok(())
}

/// The host is told that a gesture which changed nothing was cancelled.
#[test]
fn a_drag_against_the_end_is_cancelled() -> Checked {
    let mut pair = Pair::new(1000.0)?;
    let ended = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = ended.clone();
    let _monitor = pair.hosts[0].on_outcome(move |event| {
        seen.borrow_mut().push(event.outcome.clone());
        Ok(())
    })?;
    pair.pointer(0, 0.0, PRESS)?;
    assert_eq!(pair.pointer(0, 9.0, PointerKind::Move)?, 1000.0);
    assert_eq!(pair.pointer(0, 9.0, RELEASE)?, 1000.0);
    pair.ui.flush(std::time::Duration::ZERO)?;
    assert_eq!(*ended.borrow(), [EditOutcome::Cancelled]);
    Ok(())
}

/// Zero has no place on the scale, but a drag that began there can go back.
#[test]
fn a_drag_returns_to_zero() -> Checked {
    let mut pair = Pair::new(1.0)?;
    pair.ui.set_number(&pair.both[0].1, 0.0)?;
    pair.pointer(0, 0.0, PRESS)?;
    assert!(pair.pointer(0, 9.0, PointerKind::Move)? > 0.01);
    assert_eq!(pair.pointer(0, 0.0, PointerKind::Move)?, 0.0);
    assert_eq!(pair.pointer(0, 0.0, RELEASE)?, 0.0);
    Ok(())
}

#[test]
fn a_cancelled_press_is_not_half_a_double_click() -> Checked {
    let mut pair = Pair::new(2.0)?;
    for escape in [true, false] {
        pair.pointer(0, 0.0, PRESS)?;
        if escape {
            for action in [KeyAction::Press, KeyAction::Release] {
                pair.ui.key_input(KeyCode::Escape, action)?;
            }
        }
        pair.pointer(0, 0.0, RELEASE)?;
        let value = if escape { 2.0 } else { 1.0 };
        assert_eq!(pair.pointer(0, 0.0, PRESS)?, value);
        assert_eq!(pair.pointer(0, 0.0, RELEASE)?, value);
        pair.ui.set_number(&pair.both[0].1, 2.0)?;
        // The next round begins anew.
        pair.ui.flush(std::time::Duration::from_secs(5))?;
    }
    Ok(())
}

/// Another write ends the edit. The dial lets go, and the interface goes on.
#[test]
fn a_write_from_elsewhere_ends_the_gesture() -> Checked {
    for released in [false, true] {
        let mut pair = Pair::new(2.0)?;
        pair.pointer(0, 0.0, PRESS)?;
        assert!(pair.pointer(0, 9.0, PointerKind::Move)? > 2.0);
        pair.hosts[0].write_base(5.0)?;
        if !released {
            assert_eq!(pair.pointer(0, 20.0, PointerKind::Move)?, 5.0);
        }
        assert_eq!(pair.pointer(0, 20.0, RELEASE)?, 5.0);
        let dial = pair.both[0].1.clone();
        pair.ui.flush(std::time::Duration::ZERO)?;
        assert!(
            pert_ui::testing::Driver::new(&mut pair.ui)
                .semantics(&dial)?
                .invalid
        );
        // The next gesture starts from the new value.
        pair.pointer(0, 0.0, PRESS)?;
        assert!(pair.pointer(0, 9.0, PointerKind::Move)? > 5.0);
        assert!(pair.pointer(0, 9.0, RELEASE)? > 5.0);
    }
    Ok(())
}

/// The wheel and the keys neither disturb a drag nor reach what lies behind the dial.
#[test]
fn a_drag_keeps_the_wheel_and_the_keys() -> Checked {
    let mut pair = Pair::new(1000.0)?;
    let edits = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = edits.clone();
    let _monitor = pair.hosts[0].on_outcome(move |_| {
        count.set(count.get() + 1);
        Ok(())
    })?;
    let (dial, center) = (pair.both[0].1.clone(), pair.ui.bounds(&pair.both[0].1)?);
    let center = center.ok_or("bounds")?.center();
    pair.ui.focus(&dial)?;
    let up = PointerKind::Scroll(Point::new(0.0, -1.0)?);
    let wheel = |pair: &mut Pair| pair.ui.pointer_input(PointerEvent::new(center, up));
    // At the end there is nothing to edit.
    assert_eq!(wheel(&mut pair)?, InputOutcome::Handled);
    pair.ui.flush(std::time::Duration::ZERO)?;
    assert_eq!(edits.get(), 0);
    pair.pointer(0, 0.0, PRESS)?;
    let value = pair.pointer(0, -9.0, PointerKind::Move)?;
    assert_eq!(wheel(&mut pair)?, InputOutcome::Handled);
    for key in [KeyCode::Home, KeyCode::ArrowUp, KeyCode::Backspace] {
        let left = pair.left.get();
        pair.ui.key_input(key, KeyAction::Press)?;
        assert_eq!(pair.left.get(), left, "{key:?}");
        pair.ui.key_input(key, KeyAction::Release)?;
    }
    assert_eq!(pair.pointer(0, -9.0, RELEASE)?, value);
    pair.ui.flush(std::time::Duration::ZERO)?;
    assert_eq!(edits.get(), 1);
    // A key that the dial has no use for does reach what lies behind.
    let left = pair.left.get();
    pair.ui.key_input(KeyCode::KeyA, KeyAction::Press)?;
    assert_eq!(pair.left.get(), left + 1);
    Ok(())
}

/// A dial on its own, whose edits wait until the test answers them.
struct Asked {
    ui: Runtime,
    dial: WidgetId,
    parameter: Parameter<f32>,
    host: pert_ui::parameter::RemoteHost<f32>,
    /// The keys that the dial left to what lies behind it.
    left: std::rc::Rc<std::cell::Cell<u32>>,
    sent: std::rc::Rc<std::cell::RefCell<Option<pert_ui::parameter::RemoteCommit<f32>>>>,
}

impl Asked {
    fn new() -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(pert_ui::Viewport::new(120.0, 120.0, 1.0)?)?;
        let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
        let id = pert_ui::parameter::ParameterId::new(1, 1, "rate")?;
        let (parameter, host) = ui.remote_parameter(id, spec)?;
        host.resynchronize(5.0)?;
        let sent = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = sent.clone();
        host.on_submit(move |request| {
            slot.replace(Some(request.clone()));
            Ok(())
        })?;
        let knob = ProgressiveKnob::new(parameter.clone(), scale()?);
        let left = std::rc::Rc::new(std::cell::Cell::new(0));
        let behind = Behind {
            controls: Some(Element::new("rate", knob)),
            keys: left.clone(),
        };
        let root = ui.mount_tree(Element::new("behind", behind))?;
        ui.flush(std::time::Duration::ZERO)?;
        let dial = ui.children(&root)?[0].clone();
        Ok(Self {
            ui,
            dial,
            parameter,
            host,
            left,
            sent,
        })
    }

    fn driver(&mut self) -> pert_ui::testing::Driver<'_> {
        pert_ui::testing::Driver::new(&mut self.ui)
    }

    fn key(&mut self, key: KeyCode) -> Checked {
        self.driver().key(key)?;
        self.driver().settle()?;
        Ok(())
    }

    fn click(&mut self) -> Checked {
        let dial = self.dial.clone();
        self.driver().click(&dial)?;
        self.driver().settle()?;
        Ok(())
    }

    fn answer(&mut self, accept: bool) -> Checked {
        use pert_ui::parameter::AuthorityResponse;
        let request = self.sent.take().ok_or("Nothing was sent")?;
        let answer = if accept {
            AuthorityResponse::Accepted(*request.value())
        } else {
            AuthorityResponse::Rejected
        };
        self.host.respond(&request, answer)?;
        self.driver().settle()?;
        Ok(())
    }

    fn semantics(&mut self) -> Checked<Semantics> {
        let dial = self.dial.clone();
        Ok(self.driver().semantics(&dial)?)
    }

    fn value(&self) -> Checked<f32> {
        Ok(self.parameter.snapshot().get()?.base)
    }
}

/// The document's answer can take longer than the next update.
#[test]
fn a_dial_that_waits_for_an_answer_keeps_the_focus() -> Checked {
    let mut asked = Asked::new()?;
    asked.click()?;
    for _ in 0..2 {
        let before = asked.value()?;
        asked.key(KeyCode::ArrowUp)?;
        assert_eq!(asked.ui.focused(), Some(asked.dial.clone()));
        let waiting = asked.semantics()?;
        assert!(!waiting.disabled && waiting.actions.is_empty());
        let request = asked.sent.borrow().clone();
        // Another key changes nothing yet.
        asked.key(KeyCode::ArrowUp)?;
        assert_eq!(*asked.sent.borrow(), request);
        asked.answer(true)?;
        assert!(asked.value()? > before);
    }
    Ok(())
}

#[test]
fn a_click_before_an_edit_is_not_half_a_double_click_after_it() -> Checked {
    let mut asked = Asked::new()?;
    asked.click()?;
    asked.key(KeyCode::Home)?;
    asked.answer(true)?;
    asked.click()?;
    assert!(asked.sent.borrow().is_none());
    assert_eq!(asked.value()?, 0.01);
    Ok(())
}

#[test]
fn an_old_refusal_does_not_mark_a_new_edit() -> Checked {
    let mut asked = Asked::new()?;
    asked.click()?;
    asked.key(KeyCode::ArrowUp)?;
    asked.answer(false)?;
    assert!(asked.semantics()?.invalid);
    assert_eq!(asked.value()?, 5.0);
    asked.ui.key_input(KeyCode::ArrowUp, KeyAction::Press)?;
    asked.driver().settle()?;
    assert!(!asked.semantics()?.invalid);
    asked.ui.key_input(KeyCode::ArrowUp, KeyAction::Release)?;
    asked.driver().settle()?;
    asked.answer(true)?;
    assert!(!asked.semantics()?.invalid);
    Ok(())
}

#[test]
fn a_dial_that_waits_keeps_the_input_from_what_lies_behind() -> Checked {
    let mut asked = Asked::new()?;
    asked.click()?;
    asked.key(KeyCode::ArrowUp)?;
    let left = asked.left.get();
    asked.ui.key_input(KeyCode::Home, KeyAction::Press)?;
    assert_eq!(asked.left.get(), left);
    asked.ui.key_input(KeyCode::Home, KeyAction::Release)?;
    let at = Point::new(60.0, 60.0)?;
    for kind in [PointerKind::Scroll(Point::new(0.0, 1.0)?), PRESS] {
        let outcome = asked.ui.pointer_input(PointerEvent::new(at, kind))?;
        assert_eq!(outcome, InputOutcome::Handled);
    }
    asked.ui.pointer_input(PointerEvent::new(at, RELEASE))?;
    asked.driver().settle()?;
    assert_eq!(asked.ui.focused(), Some(asked.dial.clone()));
    asked.answer(true)
}

#[test]
fn a_second_key_before_the_next_update_is_no_error() -> Checked {
    let mut asked = Asked::new()?;
    asked.click()?;
    for action in [
        KeyAction::Press,
        KeyAction::Release,
        KeyAction::Press,
        KeyAction::Release,
    ] {
        asked.ui.key_input(KeyCode::ArrowUp, action)?;
    }
    asked.driver().settle()?;
    asked.answer(true)?;
    assert!(!asked.semantics()?.invalid);
    assert!(asked.sent.borrow().is_none());
    Ok(())
}
