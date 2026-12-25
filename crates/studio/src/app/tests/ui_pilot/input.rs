//! Local pointer and focus operations. The caller supplies a freshly resolved
//! target and verifies the application effect separately.
use super::*;

pub(super) enum Finish {
    Release,
    Cancel,
    Leave,
}

fn abandon(ui: &mut Runtime, at: Point) -> TestResult {
    let cancelled = ui.cancel_input();
    let released = ui.pointer_input(
        PointerEvent::new(at, PointerKind::Release(PointerButton::Primary)).outside(),
    );
    cancelled?;
    released?;
    Driver::new(ui).settle()?;
    Ok(())
}

pub(super) fn click(ui: &mut Runtime, target: &Target) -> TestResult {
    gesture(ui, target, None, Finish::Release)
}

pub(super) fn gesture(
    ui: &mut Runtime,
    target: &Target,
    movement: Option<Point>,
    finish: Finish,
) -> TestResult {
    let start = ready(ui, target)?;
    let end = match movement {
        Some(delta) => Point::new(start.x() + delta.x(), start.y() + delta.y())?,
        None => start,
    };
    let result = (|| -> TestResult {
        press(ui, &target.record, start)?;
        if movement.is_some() {
            Driver::new(ui).settle()?;
            pointer(ui, end, PointerKind::Move)?;
        }
        match finish {
            Finish::Release => pointer(ui, end, PointerKind::Release(PointerButton::Primary)),
            Finish::Cancel => Ok(()),
            Finish::Leave => {
                ui.pointer_input(PointerEvent::new(end, PointerKind::Leave).outside())?;
                Err("Left window during drag".into())
            }
        }
    })();
    if (result.is_err() || matches!(finish, Finish::Cancel))
        && let Err(cleanup) = abandon(ui, end)
    {
        return match result {
            Err(error) => Err(format!("{error}. Input cleanup failed: {cleanup}").into()),
            Ok(()) => Err(cleanup),
        };
    }
    result
}

pub(super) fn focus(ui: &mut Runtime, target: &Target) -> TestResult {
    ready(ui, target)?;
    ui.focus(&target.widget)?;
    Driver::new(ui).settle()?;
    if ui.focused().as_ref() != Some(&target.widget) {
        return Err("Focus did not reach target".into());
    }
    Ok(())
}

pub(super) fn hover(ui: &mut Runtime, target: &Target) -> Checked<Point> {
    let at = ready(ui, target)?;
    pointer(ui, at, PointerKind::Move)?;
    Ok(at)
}

pub(super) fn scroll(ui: &mut Runtime, target: &Target, delta: Point) -> TestResult {
    let at = ready(ui, target)?;
    pointer(ui, at, PointerKind::Scroll(delta))
}

#[test]
fn stale_and_modal_targets_reject_every_operation() -> TestResult {
    let mut lab = Lab::new()?;
    let hold = child(&lab.ui, &lab.root, "keyboard-hold")?;
    let original = lab.target(hold.clone())?;
    lab.ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let reject = |ui: &mut Runtime, target: &Target, expected: &str| -> TestResult {
        let before = ui.inspect();
        let delta = Point::new(0., -12.)?;
        assert_eq!(hover(ui, target).unwrap_err().to_string(), expected);
        for result in [
            click(ui, target),
            focus(ui, target),
            scroll(ui, target, delta),
            gesture(ui, target, Some(delta), Finish::Cancel),
        ] {
            assert_eq!(result.unwrap_err().to_string(), expected);
        }
        assert_eq!(ui.inspect(), before);
        Ok(())
    };
    reject(&mut lab.ui, &original, "Stale target")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(KeyChord::primary('p').shifted(), KeyCode::KeyP)?;
    driver.settle()?;
    let current = lab.target(hold)?;
    reject(&mut lab.ui, &current, "Blocked by command palette")
}
