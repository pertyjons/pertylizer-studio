//! Studio expectations for the Connection Lab. Compare peers in the same settled view.
use super::*;
use serde_json::{Value, json};

const ROW: [&str; 4] = ["frequency", "octave", "detune", "pulse_width"];
const TOLERANCE: f32 = 0.5;

fn aligned(cells: &[ComponentInspection]) -> TestResult {
    let first = cells.first().ok_or("Missing row")?;
    let [x, y, width, height] = first.details.box_model.border_box.ok_or("Missing cell")?;
    let tolerance = TOLERANCE * first.view_scale;
    let mut next = x;
    for cell in cells {
        if cell.window != first.window || cell.view_scale != first.view_scale {
            return Err("Incomparable dial coordinates".into());
        }
        let [left, top, w, h] = cell.details.box_model.border_box.ok_or("Unmeasured cell")?;
        if !cell.visible || w <= 0. || h <= 0. {
            return Err(format!("Missing dial {}", cell.key).into());
        }
        if left < next - tolerance {
            return Err(format!("{} overlaps previous dial by {}", cell.key, next - left).into());
        }
        if (left - next).abs() > tolerance
            || (top - y).abs() > tolerance
            || (width - w).abs() > tolerance
            || (height - h).abs() > tolerance
        {
            return Err(format!(
                "{} expected [{next}, {y}, {width}, {height}], got [{left}, {top}, {w}, {h}]",
                cell.key
            )
            .into());
        }
        next = left + w;
    }
    Ok(())
}

fn row(lab: &Lab) -> Checked<Vec<ComponentInspection>> {
    let card = lab.card()?;
    ROW.iter()
        .map(|key| inspect(&lab.ui, &child(&lab.ui, &card, key)?))
        .collect()
}

fn visibility(c: &ComponentInspection) -> Checked<Option<String>> {
    if !c.visible {
        return Ok(Some(format!("{} hidden", c.key)));
    }
    let [_, _, w, h] = c.details.box_model.border_box.ok_or("Missing geometry")?;
    let [_, _, cw, ch] = c.details.validation.clip.ok_or("Missing clip")?;
    if cw <= 0. || ch <= 0. {
        return Ok(Some(format!("{} has no visible area", c.key)));
    }
    Ok((w - cw > TOLERANCE || h - ch > TOLERANCE)
        .then(|| format!("{} clipped to {cw:.1} × {ch:.1} of {w:.1} × {h:.1}", c.key)))
}

fn measure(lab: &Lab) -> Checked<Value> {
    let ui = &lab.ui;
    let result = ui.query(
        &InspectionQuery::components(Selector::Id(ui.inspection_id(&lab.root)?))
            .depth(Depth::Subtree)
            .detail(Detail::Full)
            .validation()
            .limit(4096),
    );
    if result.truncated || result.components.is_empty() {
        return Err("Incomplete workspace inspection".into());
    }
    let mut failures = Vec::new();
    let mut notes = Vec::new();
    for issue in result.validation.ok_or("Missing validation")?.issues {
        let detail = format!("{:?} {:?} {}", issue.code, issue.components, issue.message);
        match issue.code {
            ValidationCode::UnexpectedOverlap
            | ValidationCode::EmptyHitArea
            | ValidationCode::ExceedsFixedHeight
            | ValidationCode::ExceedsFixedWidth
            | ValidationCode::EscapesParent => failures.push(detail),
            _ => notes.push(detail),
        }
    }
    for c in result.components.iter().filter(|c| c.visible) {
        if c.details.properties.contains_key("text_error") {
            failures.push(format!("{} text layout failed", c.key));
        }
        if c.details.properties.get("truncated") == Some(&InspectValue::Bool(true)) {
            notes.push(format!("{} reports shortened text", c.key));
        }
    }
    if let Err(error) = aligned(&row(lab)?) {
        failures.push(error.to_string());
    }
    let transport = child(ui, &lab.root, "transport")?;
    let toolbar = inspect(ui, &transport)?;
    let help = child(ui, &lab.root, "status-help")?;
    let mut controls = vec![
        inspect(ui, &child(ui, &transport, "audition-panic")?)?,
        inspect(ui, &child(ui, &help, "status")?)?,
    ];
    for key in [
        "bpm",
        "active-instrument",
        "pin-instrument",
        "keyboard-hold",
        "detach-keyboard",
        "clear-history",
        "piano-keys",
        "toggle-patch-panels",
        "add-module",
        "reset-parameter",
        "connections",
    ] {
        controls.push(inspect(ui, &child(ui, &lab.root, key)?)?);
    }
    let Some(InspectValue::List(collapsed)) = toolbar.details.properties.get("collapsed_keys")
    else {
        return Err("Missing toolbar metadata".into());
    };
    if !collapsed.is_empty() {
        controls.push(inspect(ui, &child(ui, &transport, "more")?)?);
    }
    for control in controls {
        if let Some(message) = visibility(&control)? {
            failures.push(message);
        }
    }
    for (parent, label, peer) in [
        ("patch-tools", "instrument", "add-module"),
        ("status-bar", "status", "zoom-reset"),
    ] {
        let bar = child(ui, &lab.root, parent)?;
        let midpoint = |key| -> Checked<_> {
            let item = inspect(ui, &child(ui, &bar, key)?)?;
            Ok(center(&item)?.y())
        };
        let offset = midpoint(label)? - midpoint(peer)?;
        if offset.abs() > TOLERANCE {
            failures.push(format!("{label} vertically offset from {peer} by {offset}"));
        }
    }
    let header = child(ui, &lab.root, "patch-tools")?;
    let mut previous = 0.;
    for key in [
        "toggle-patch-panels",
        "instrument",
        "add-module",
        "connections",
        "reset-parameter",
    ] {
        let control = inspect(ui, &child(ui, &header, key)?)?;
        let [left, _, width, _] = control
            .details
            .box_model
            .border_box
            .ok_or("Missing patch control")?;
        if left < previous - TOLERANCE || width <= 0. {
            failures.push(format!("Unexpected patch header position for {key}"));
        }
        if key == "instrument"
            && control.details.properties.get("truncated") == Some(&InspectValue::Bool(true))
        {
            failures.push("Connection Lab instrument name shortened".to_owned());
        }
        previous = left + width;
    }
    let canvas = inspect(ui, &child(ui, &lab.root, "canvas")?)?;
    let visible = canvas
        .details
        .validation
        .clip
        .ok_or("Missing canvas clip")?;
    if !canvas.visible || visible[2] <= 0. || visible[3] <= 0. {
        failures.push("Canvas unavailable".to_owned());
    } else if visible[3] < 64. {
        let warning = format!(
            "Only {:.1} logical pixels of canvas height visible",
            visible[3]
        );
        failures.push(warning);
    }
    Ok(json!({"components":result.matched,"notes":notes,"failures":failures,"canvas":visible}))
}

#[test]
fn connection_lab_layout() -> TestResult {
    let mut results = Vec::new();
    let mut errors = Vec::new();
    for (width, height) in [(900_u16, 600_u16), (1280, 820), (1920, 1080)] {
        for percent in [100, 125] {
            for (theme, mode) in [
                ("dark", pert_ui::ThemeMode::Dark),
                ("light", pert_ui::ThemeMode::Light),
            ] {
                let key = format!("lab-{width}-{percent}-{theme}");
                let lab = Lab::at(
                    Viewport::new(f32::from(width), f32::from(height), 1.)?,
                    pert_ui::UiZoom::new(f64::from(percent) / 100.)?,
                    mode,
                )?;
                let mut data = measure(&lab)?;
                if data["failures"] != json!([]) {
                    errors.push(format!("{key}: {}", data["failures"]));
                }
                data["scene"] = json!(key);
                results.push(data);
            }
        }
    }
    if let Some(path) = std::env::var_os("STUDIO_UI_EVIDENCE") {
        let mut file = tempfile::Builder::new()
            .prefix("layout-")
            .suffix(".json")
            .tempfile_in(path)?;
        serde_json::to_writer_pretty(&mut file, &results)?;
        let (_, path) = file.keep()?;
        eprintln!("Layout in {}", path.display());
    }
    assert!(errors.is_empty(), "{errors:?}");
    Ok(())
}

#[test]
fn displaced_overlapping_and_incomparable_dials_fail() -> TestResult {
    let lab = Lab::new()?;
    let cells = row(&lab)?;
    aligned(&cells)?;
    for (dx, dy) in [(3., 0.), (0., 2.), (-3., 0.)] {
        let mut changed = cells.clone();
        let bounds = changed[1]
            .details
            .box_model
            .border_box
            .as_mut()
            .ok_or("No dial")?;
        bounds[0] += dx;
        bounds[1] += dy;
        assert!(aligned(&changed).is_err());
    }
    let mut changed = cells;
    changed[1].view_scale *= 2.;
    assert!(aligned(&changed).is_err());
    Ok(())
}

#[test]
fn clipped_status_text_and_empty_controls_are_detected() -> TestResult {
    let lab = Lab::new()?;
    let help = child(&lab.ui, &lab.root, "status-help")?;
    let mut status = inspect(&lab.ui, &child(&lab.ui, &help, "status")?)?;
    assert_eq!(visibility(&status)?, None);
    status
        .details
        .validation
        .clip
        .as_mut()
        .ok_or("Missing clip")?[3] = 2.;
    assert!(visibility(&status)?.is_some_and(|s| s.contains("clipped")));
    let mut hold = inspect(&lab.ui, &child(&lab.ui, &lab.root, "keyboard-hold")?)?;
    hold.details.validation.clip = Some([0.; 4]);
    assert!(visibility(&hold)?.is_some_and(|s| s.contains("no visible area")));
    assert!(center(&hold).is_err());
    Ok(())
}

fn click(lab: &mut Lab, parent: &WidgetId, key: &str) -> Checked<WidgetId> {
    let id = child(&lab.ui, parent, key)?;
    let target = inspect(&lab.ui, &id)?;
    let at = center(&target)?;
    pointer(&mut lab.ui, at, PointerKind::Press(PointerButton::Primary))?;
    pointer(
        &mut lab.ui,
        at,
        PointerKind::Release(PointerButton::Primary),
    )?;
    Ok(id)
}

#[test]
fn compact_actions_and_resize() -> TestResult {
    let large = Viewport::new(1280., 820., 1.)?;
    let mut lab = Lab::at(large, pert_ui::UiZoom::new(1.25)?, pert_ui::ThemeMode::Dark)?;
    let root = lab.root.clone();
    let panels = |ui: &Runtime| -> Checked<_> {
        [
            "piano-keys",
            "note-plot",
            "canvas",
            "instrument-tree",
            "module-tree",
        ]
        .map(|key| -> Checked<_> {
            Ok(ui.bounds(&child(ui, &root, key)?)?.ok_or("Missing panel")?)
        })
        .into_iter()
        .collect::<Checked<Vec<_>>>()
    };
    let initial = panels(&lab.ui)?;
    lab.ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let compact = panels(&lab.ui)?;
    let toggle = click(&mut lab, &root, "toggle-patch-panels")?;
    let canvas = child(&lab.ui, &root, "canvas")?;
    let wide = lab.ui.bounds(&canvas)?.ok_or("Missing canvas")?;
    assert!(wide.width() >= compact[2].width() + compact[3].width());
    lab.ui.focus(&toggle)?;
    Driver::new(&mut lab.ui).key(KeyCode::Space)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(panels(&lab.ui)?, compact);
    let transport = child(&lab.ui, &root, "transport")?;
    let select = inspect(&lab.ui, &child(&lab.ui, &transport, "active-instrument")?)?;
    assert_eq!(visibility(&select)?, None);
    // Only the name may be shortened: its label and the pin stay whole.
    assert!(
        !lab.ui
            .inspect()
            .components
            .iter()
            .any(|c| c.visible && c.details.properties.contains_key("label_truncated"))
    );
    click(&mut lab, &transport, "more")?;
    for key in ["navigator", "position", "time-signature", "audio-status"] {
        let control = inspect(&lab.ui, &child(&lab.ui, &transport, key)?)?;
        assert_eq!(visibility(&control)?, None);
    }
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).settle()?;
    let hold = click(&mut lab, &root, "keyboard-hold")?;
    assert_eq!(
        Driver::new(&mut lab.ui).semantics(&hold)?.value,
        Some(SemanticValue::Bool(true))
    );
    let pin = click(&mut lab, &root, "pin-instrument")?;
    assert_eq!(
        Driver::new(&mut lab.ui).semantics(&pin)?.value,
        Some(SemanticValue::Bool(true))
    );
    lab.ui.set_viewport(large)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(panels(&lab.ui)?, initial);
    lab.ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    click(&mut lab, &root, "detach-keyboard")?;
    assert!(
        lab.ui
            .take_presentation_requests()?
            .into_iter()
            .any(|r| matches!(r.action(), pert_ui::PresentationAction::Detach { .. }))
    );
    Ok(())
}
