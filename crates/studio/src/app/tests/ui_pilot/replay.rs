//! Closed, synthetic Connection Lab traces. Never record user keystrokes or runtime IDs.
use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
enum Step {
    ClickHold,
    FocusAndSpace,
    Hover,
    Scroll,
    Drag,
    Cancel,
    LeaveDuringDrag,
    Palette,
    SetFrequency,
}

fn dial(lab: &Lab) -> Checked<Target> {
    let field = child(&lab.ui, &lab.card()?, "frequency")?;
    lab.target(child(&lab.ui, &field, "knob")?)
}

fn hover(lab: &mut Lab, knob: &Target) -> TestResult {
    let at = input::hover(&mut lab.ui, knob)?;
    let cursor = lab.ui.cursor_icon();
    lab.ui
        .pointer_input(PointerEvent::new(at, PointerKind::Leave).outside())?;
    if cursor == pert_ui::CursorIcon::Default
        || lab.ui.cursor_icon() != pert_ui::CursorIcon::Default
    {
        return Err("Missing dial hover or cursor reset".into());
    }
    Ok(())
}

fn scroll(lab: &mut Lab, record: &mut Value) -> TestResult {
    let bounds = |lab: &Lab| -> Checked<pert_ui::Rect> {
        lab.ui
            .bounds(&lab.card()?)?
            .ok_or_else(|| "No card bounds".into())
    };
    let before = bounds(lab)?;
    let delta = Point::new(0., 18.)?;
    let outside = lab.target(child(&lab.ui, &lab.root, "keyboard-hold")?)?;
    input::scroll(&mut lab.ui, &outside, delta)?;
    if bounds(lab)? != before {
        return Err("Wheel outside canvas moved the card".into());
    }
    let fresh = observed_target(lab.target(child(&lab.ui, &lab.root, "canvas")?)?, record);
    input::scroll(&mut lab.ui, &fresh, delta)?;
    if bounds(lab)? == before {
        return Err("Wheel over canvas did not move the card".into());
    }
    Ok(())
}

fn hold(ui: &mut Runtime, target: &Target, expected: bool) -> TestResult {
    if expected {
        input::click(ui, target)?;
    } else {
        input::focus(ui, target)?;
        let mut driver = Driver::new(ui);
        driver.key(KeyCode::Space)?;
        driver.settle()?;
    }
    if Driver::new(ui).semantics(&target.widget)?.value != Some(SemanticValue::Bool(expected)) {
        return Err(format!("Expected Hold to be {expected}").into());
    }
    Ok(())
}

fn observed_target(target: Target, record: &mut Value) -> Target {
    let component = &target.record;
    record["target"] = json!({
        "key":component.key, "path":component.path, "bounds":component.details.box_model.border_box,
        "clip":component.details.validation.clip, "visible":component.visible, "scale":component.view_scale
    });
    target
}

fn perform(lab: &mut Lab, step: Step, record: &mut Value) -> TestResult {
    if lab.ui.current_window() != lab.ui.primary_window() {
        return Err("Expected primary window".into());
    }
    match step {
        Step::Hover => hover(lab, &observed_target(dial(lab)?, record)),
        Step::Scroll => scroll(lab, record),
        Step::ClickHold | Step::FocusAndSpace => {
            let target = observed_target(
                lab.target(child(&lab.ui, &lab.root, "keyboard-hold")?)?,
                record,
            );
            hold(&mut lab.ui, &target, matches!(step, Step::ClickHold))
        }
        Step::SetFrequency => {
            let target = observed_target(lab.target(lab.frequency()?)?, record);
            edit(&mut lab.ui, &target, "512.5")
        }
        Step::Palette => {
            let mut driver = Driver::new(&mut lab.ui);
            driver.chord(KeyChord::primary('p').shifted(), KeyCode::KeyP)?;
            driver.settle()?;
            Ok(())
        }
        Step::Drag | Step::Cancel | Step::LeaveDuringDrag => {
            let target = observed_target(dial(lab)?, record);
            let finish = match step {
                Step::LeaveDuringDrag => input::Finish::Leave,
                Step::Cancel => input::Finish::Cancel,
                _ => input::Finish::Release,
            };
            input::gesture(&mut lab.ui, &target, Some(Point::new(0., -12.)?), finish)
        }
    }
}

fn replay(lab: &mut Lab, trace: &[Step], records: &mut Vec<Value>) -> TestResult {
    for (index, step) in trace.iter().enumerate() {
        let mut record = json!({"action":format!("{step:?}")});
        let before = lab.owner.borrow().core.snapshot().revision();
        let result = perform(lab, *step, &mut record).and_then(|()| {
            let changed = lab.owner.borrow().core.snapshot().revision() != before;
            record["document_changed"] = json!(changed);
            if changed != matches!(step, Step::Drag | Step::SetFrequency) {
                return Err("Unexpected document revision after gesture".into());
            }
            Ok(())
        });
        if let Err(error) = &result {
            record["stop"] = json!(error.to_string());
        }
        records.push(record);
        result.map_err(|error| format!("Step {} {step:?}: {error}", index + 1))?;
    }
    Ok(())
}

fn exercise(
    lab: &mut Lab,
    steps: &[Step],
    stop: Option<&str>,
    dir: &std::path::Path,
    report: &mut Value,
) -> TestResult {
    let before = lab.owner.borrow().core.snapshot().revision();
    let mut records = Vec::new();
    let observed = replay(lab, steps, &mut records)
        .err()
        .map(|error| error.to_string());
    report["steps"] = json!(records);
    report["stop"] = json!(observed);
    if observed.is_some() {
        match evidence::stopped_window(&mut lab.ui, dir) {
            Ok(image) => report["image"] = image,
            Err(error) => {
                report["capture_error"] = json!(error.to_string());
                return Err(format!("Capture failed after {observed:?}: {error}").into());
            }
        }
    }
    if observed.as_deref() != stop {
        return Err(format!("Expected stop {stop:?}, observed {observed:?}").into());
    }
    if stop.is_some() {
        if matches!(steps.first(), Some(Step::Palette)) {
            Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        }
        // An abandoned drag must no longer react to pointer motion.
        let hold = lab.target(child(&lab.ui, &lab.root, "keyboard-hold")?)?;
        input::hover(&mut lab.ui, &hold)?;
        if lab.owner.borrow().core.snapshot().revision() != before {
            return Err("Interrupted gesture changed the project".into());
        }
        let mut recovery = Vec::new();
        let result = replay(lab, &[Step::SetFrequency], &mut recovery);
        report["recovery"] = json!(recovery);
        result?;
    }
    let value = lab.field()?["native_value"]
        .as_f64()
        .ok_or("Missing frequency")?;
    report["hz"] = json!(value);
    if (stop.is_some() && value != 512.5) || value <= 440. {
        return Err(format!("Unexpected final value {value} Hz").into());
    }
    Ok(())
}

fn repeat(case: &str, steps: &[Step], stop: Option<&str>) -> TestResult {
    let base = std::env::var_os("STUDIO_UI_EVIDENCE");
    let mut previous = None;
    for attempt in 1..=2 {
        let mut lab = Lab::new()?;
        let mut dir = match &base {
            Some(path) => tempfile::Builder::new()
                .prefix("replay-")
                .tempdir_in(path)?,
            None => tempfile::tempdir()?,
        };
        let viewport = lab.ui.viewport();
        let mut report = json!({"case":case,"attempt":attempt,"fixture":"Connection Lab",
            "viewport":[viewport.width(),viewport.height()],"zoom":lab.ui.ui_settings().zoom()?.get(),
            "expected_stop":stop,"planned":steps.iter().map(|s|format!("{s:?}")).collect::<Vec<_>>()});
        let result = exercise(&mut lab, steps, stop, dir.path(), &mut report).and_then(|()| {
            if previous
                .as_ref()
                .is_some_and(|first| first != &report["hz"])
            {
                return Err("Fresh runs produced different frequencies".into());
            }
            Ok(())
        });
        if let Err(error) = &result {
            report["error"] = json!(error.to_string());
            if report["image"].is_null() && report["capture_error"].is_null() {
                match evidence::stopped_window(&mut lab.ui, dir.path()) {
                    Ok(image) => report["image"] = image,
                    Err(error) => report["capture_error"] = json!(error.to_string()),
                }
            }
        }
        if base.is_some() || result.is_err() {
            dir.disable_cleanup(true);
            eprintln!("Replay evidence in {}", dir.path().display());
            std::fs::write(
                dir.path().join(format!("{case}-{attempt}.json")),
                serde_json::to_vec_pretty(&report)?,
            )?;
        }
        result?;
        previous = Some(report["hz"].clone());
    }
    Ok(())
}

#[test]
fn blocked_trace_repeats_and_stops_before_later_input() -> TestResult {
    repeat(
        "palette",
        &[Step::Palette, Step::SetFrequency, Step::Drag],
        Some("Step 2 SetFrequency: Blocked by command palette"),
    )
}

#[test]
fn leaving_during_drag_cancels_and_recovers() -> TestResult {
    repeat(
        "leave",
        &[Step::LeaveDuringDrag, Step::SetFrequency],
        Some("Step 1 LeaveDuringDrag: Left window during drag"),
    )
}

#[test]
fn pointer_trace_repeats_on_fresh_projects() -> TestResult {
    repeat(
        "gestures",
        &[
            Step::ClickHold,
            Step::FocusAndSpace,
            Step::Hover,
            Step::Cancel,
            Step::Scroll,
            Step::Drag,
        ],
        None,
    )
}

#[test]
fn replay_rejects_a_detached_window() -> TestResult {
    let mut lab = Lab::new()?;
    let tabs = child(&lab.ui, &lab.root, "views")?;
    let patch = lab.ui.find(&tabs, &["patch"])?.ok_or("Missing patch")?;
    let prepared = lab
        .ui
        .prepare_detach(&patch, NativeWindowOptions::new("Patch")?)?;
    let detached = lab.ui.commit_detach(prepared)?;
    lab.ui.select_window(&detached)?;
    lab.ui.flush_windows(lab.ui.now())?;
    let error = replay(&mut lab, &[Step::Drag], &mut Vec::new()).unwrap_err();
    assert_eq!(error.to_string(), "Step 1 Drag: Expected primary window");
    assert_eq!(lab.field()?["native_value"], 440.);
    Ok(())
}
