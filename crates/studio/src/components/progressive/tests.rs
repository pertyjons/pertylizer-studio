use super::*;
use pert_ui::{KeyAction, PointerButton, Runtime};

#[test]
fn every_decade_takes_an_equal_share_of_the_turn() -> Result<(), String> {
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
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
fn read_only_parameter_stays_focusable_and_refuses_edits() -> Result<(), Box<dyn std::error::Error>>
{
    use pert_ui::{
        Element, KeyCode, Viewport,
        parameter::{ParameterId, ParameterSpec},
        testing::Driver,
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?.read_only();
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    let root = ui.mount_tree(Element::new("rate", ProgressiveKnob::new(parameter, scale)))?;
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
            maximum: Some(super::decimal(f32::MAX)),
        })
    );
    Ok(())
}

/// A tool names a value, and gets that one or none.
#[test]
fn an_exact_number_is_set_or_refused_whole() -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::{
        PointerButton, SetNumberOutcome, Viewport,
        parameter::{ParameterId, ParameterSpec},
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    let knob = ProgressiveKnob::new(parameter.clone(), scale);
    let root = ui.mount_tree(Element::new("rate", knob))?;
    ui.flush(std::time::Duration::ZERO)?;
    let base = || -> Result<f32, RuntimeError> { Ok(parameter.snapshot().get()?.base) };
    // Beyond the scale too, as when it is typed.
    for number in [0.8, -0.0, 5000.0, 5000.0] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Set);
        assert_eq!(super::decimal(base()?), number);
        assert!(base()?.is_sign_positive());
    }
    // The last would round to zero.
    for number in [-1.0, 1e39, -1e-60] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Refused);
        assert_eq!(base()?, 5000.0);
    }
    // A gesture in progress goes on.
    let centre = ui.bounds(&root)?.ok_or("bounds")?.center();
    let press = PointerKind::Press(PointerButton::Primary);
    ui.pointer_input(PointerEvent::new(centre, press))?;
    assert_eq!(ui.set_number(&root, 1.0)?, SetNumberOutcome::Unavailable);
    let release = PointerKind::Release(PointerButton::Primary);
    ui.pointer_input(PointerEvent::new(centre, release))?;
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

/// The dial and pert-ui's knob, both from 0.01 to 1000 and both at `start`.
struct Pair {
    ui: Runtime,
    both: [(Parameter<f32>, WidgetId); 2],
    _hosts: [pert_ui::parameter::ParameterHost<f32>; 2],
}

impl Pair {
    fn new(start: f32) -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(pert_ui::Viewport::new(200.0, 400.0, 1.0)?)?;
        let id = |key| pert_ui::parameter::ParameterId::new(1, 1, key);
        let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
        let (dial, dial_host) = ui.parameter(id("dial")?, spec)?;
        let spec = ParameterSpec::new("Rate", 0.01_f32.min(start), 1000.0_f32.max(start), 1.0)?
            .with_mapping(pert_ui::ParameterMapping::Logarithmic)?;
        let (knob, knob_host) = ui.parameter(id("knob")?, spec)?;
        let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
        let root = ui.mount_tree(Element::new(
            "both",
            pert_ui::Column::new([
                Element::new("dial", ProgressiveKnob::new(dial.clone(), scale)),
                Element::new("knob", pert_ui_extras::Knob::new(knob.clone())),
            ]),
        ))?;
        ui.flush(std::time::Duration::ZERO)?;
        let children = ui.children(&root)?;
        let mut pair = Self {
            ui,
            both: [(dial, children[0].clone()), (knob, children[1].clone())],
            _hosts: [dial_host, knob_host],
        };
        for (_, id) in pair.both.clone() {
            assert_eq!(
                pair.ui.set_number(&id, start.into())?,
                pert_ui::SetNumberOutcome::Set
            );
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

    fn key(&mut self, code: KeyCode, shift: bool) -> Result<[f32; 2], Box<dyn std::error::Error>> {
        for (_, id) in self.both.clone() {
            self.ui.focus(&id)?;
            let held = shift.then_some(KeyCode::ShiftLeft);
            for (code, transition) in held
                .map(|shift| (shift, KeyAction::Press))
                .into_iter()
                .chain([(code, KeyAction::Press), (code, KeyAction::Release)])
                .chain(held.map(|shift| (shift, KeyAction::Release)))
            {
                self.ui.key_input(code, transition)?;
            }
        }
        Ok(self.values()?)
    }
}

/// The scale of the dial is its own, but it is turned as pert-ui's knob is.
#[test]
fn keys_reach_the_values_of_the_standard_knob() -> Result<(), Box<dyn std::error::Error>> {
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
fn a_drag_reaches_the_values_of_the_standard_knob() -> Result<(), Box<dyn std::error::Error>> {
    for start in [0.8, 2.04, 999.5] {
        let mut pair = Pair::new(start)?;
        let mut paths = Vec::new();
        for (parameter, id) in pair.both.clone() {
            let ui = &mut pair.ui;
            let center = ui.bounds(&id)?.ok_or("bounds")?.center();
            let primary = PointerButton::Primary;
            ui.pointer_input(PointerEvent::new(center, PointerKind::Press(primary)))?;
            let mut path = Vec::new();
            let mut y = center.y();
            // Up, on with Shift, on without it, and down again.
            for (step, shift) in [(-1.0, false), (-1.0, true), (-1.0, false), (1.0, false)] {
                let transition = |down| match down {
                    true => KeyAction::Press,
                    false => KeyAction::Release,
                };
                ui.key_input(KeyCode::ShiftLeft, transition(shift))?;
                for _ in 0..5 {
                    y += step;
                    let at = Point::new(center.x(), y)?;
                    ui.pointer_input(PointerEvent::new(at, PointerKind::Move))?;
                    path.push(*parameter.snapshot().get()?.preview_or_base());
                }
            }
            let at = Point::new(center.x(), y)?;
            ui.pointer_input(PointerEvent::new(at, PointerKind::Release(primary)))?;
            path.push(parameter.snapshot().get()?.base);
            paths.push(path);
        }
        assert_eq!(paths[0], paths[1], "{start}");
        let rising = paths[0][..15].is_sorted();
        assert!(rising && paths[0][15..20].is_sorted_by(|a, b| a >= b));
    }
    Ok(())
}

/// The ends stay exact and every step leads on, wherever a typed value lies.
#[test]
fn a_gesture_from_beyond_the_scale_goes_on_from_there() -> Result<(), Box<dyn std::error::Error>> {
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
            let dial = pair.both[0].1.clone();
            for (key, up) in [(KeyCode::ArrowUp, true), (KeyCode::ArrowDown, false)] {
                pair.ui.set_number(&dial, start.into())?;
                let [value, _] = pair.key(key, shift)?;
                // A start beyond the scale is where the way ends on that side.
                let stays = if up { start > 1000.0 } else { start < 0.01 };
                assert_eq!(value == start, stays, "{start} {value}");
                assert!(value == start || (value > start) == up, "{start} {value}");
            }
            for (key, end) in [(KeyCode::Home, 0.01), (KeyCode::End, 1000.0)] {
                pair.ui.set_number(&dial, start.into())?;
                assert_eq!(pair.key(key, shift)?[0], end, "{start}");
            }
        }
    }
    Ok(())
}

/// A zoomed canvas gives each pixel a smaller share of the turn, and finer values.
#[test]
fn a_drag_tells_its_own_pixels_apart() -> Result<(), Box<dyn std::error::Error>> {
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    let within = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
    let travel = scale.travel(2.0, &within)?;
    let mut values = Vec::new();
    for pixel in [PIXEL, PIXEL / 2.0] {
        let (_, value) = travel.drag(travel.position(2.0)?, pixel, pixel)?;
        values.push(value);
    }
    assert_eq!(values, [2.1, 2.06]);
    Ok(())
}

/// The host sees no edit for a gesture that changed nothing.
#[test]
fn a_drag_against_the_end_is_no_edit() -> Result<(), Box<dyn std::error::Error>> {
    let mut pair = Pair::new(1000.0)?;
    let (parameter, id) = pair.both[0].clone();
    let revision = parameter.snapshot().get()?.revision;
    let ui = &mut pair.ui;
    let center = ui.bounds(&id)?.ok_or("bounds")?.center();
    let primary = PointerButton::Primary;
    ui.pointer_input(PointerEvent::new(center, PointerKind::Press(primary)))?;
    let above = Point::new(center.x(), center.y() - 9.0)?;
    ui.pointer_input(PointerEvent::new(above, PointerKind::Move))?;
    ui.pointer_input(PointerEvent::new(above, PointerKind::Release(primary)))?;
    let after = parameter.snapshot().get()?;
    assert_eq!((after.base, after.revision), (1000.0, revision));
    assert!(after.edit_source.is_none());
    Ok(())
}
