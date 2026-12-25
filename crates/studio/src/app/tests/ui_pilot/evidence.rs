//! Diagnostics for the synthetic, deliberately obstructed oscillator.
use super::*;
use serde_json::{Value, json};
use std::path::Path;

fn scope(ui: &Runtime, card: &ComponentInspection, limit: usize) -> Checked<QueryResult> {
    let query = InspectionQuery::components(Selector::Id(card.id))
        .depth(Depth::Subtree)
        .detail(Detail::Full)
        .limit(limit)
        .validation();
    let result = ui.query(&query);
    if result.truncated {
        return Err(format!("Truncated card inspection at {limit} of {}", result.matched).into());
    }
    if result.components.is_empty() {
        return Err("Card disappeared".into());
    }
    Ok(result)
}

// Keep independent replies so a failed component capture cannot hide
// a usable window image. Both jobs use the same flush and runtime clock.
fn images(
    ui: &mut Runtime,
    card: &ComponentInspection,
) -> Checked<(Checked<Capture>, Checked<Capture>)> {
    ui.set_capture_support(true);
    let panel = ui.request_capture(CaptureRequest::new(CaptureTarget::Component(card.id)));
    let window = ui.request_capture(CaptureRequest::new(CaptureTarget::Window(card.window)));
    let now = ui.now();
    ui.flush(now)?;
    CpuRenderer::new().serve_captures(ui);
    let check = |image: Capture, component| -> Checked<Capture> {
        if image.window != card.window || image.component != component || image.at != now {
            return Err("Inconsistent capture target or time".into());
        }
        Ok(image)
    };
    let panel = (|| check(panel.try_reply()?.value?, Some(card.id)))();
    let window = (|| check(window.try_reply()?.value?, None))();
    Ok((panel, window))
}

fn save(directory: &Path, name: &str, capture: &Capture) -> Checked<Value> {
    std::fs::write(directory.join(name), capture.image.encode_png())?;
    Ok(
        json!({"file": name,"region":capture.region,"clipped":capture.clipped,"scale":capture.scale}),
    )
}

// A failed lookup may leave no component to capture.
pub(super) fn stopped_window(ui: &mut Runtime, directory: &Path) -> Checked<Value> {
    let window = ui.current_window().id();
    ui.set_capture_support(true);
    let request = ui.request_capture(CaptureRequest::new(CaptureTarget::Window(window)));
    let now = ui.now();
    ui.flush(now)?;
    CpuRenderer::new().serve_captures(ui);
    let image = request.try_reply()?.value?;
    if image.window != window || image.component.is_some() || image.at != now {
        return Err("Inconsistent replay capture".into());
    }
    save(directory, "stop.png", &image)
}

fn details(
    lab: &Lab,
    target: &ComponentInspection,
    card: &ComponentInspection,
    limit: usize,
    report: &mut Value,
) -> TestResult {
    report["query"]["card"] = json!(card.id);
    let scope = scope(&lab.ui, card, limit)?;
    if !scope.components.contains(target) {
        return Err("Target outside oscillator scope".into());
    }
    let Some(SemanticValue::Text(display)) = target
        .details
        .semantics
        .as_ref()
        .and_then(|s| s.value.as_ref())
    else {
        return Err("Missing frequency text".into());
    };
    report["target"]["semantic_value"] = json!(display);
    let validation = scope.validation.ok_or("Missing validation report")?;
    let issues: Vec<_> = validation
        .issues
        .iter()
        .filter(|issue| {
            scope
                .components
                .iter()
                .any(|c| issue.components.contains(&c.id))
        })
        .map(|issue| json!({"code":format!("{:?}",issue.code),"components":issue.components}))
        .collect();

    let geometry: Vec<_> = scope
        .components
        .iter()
        .map(|c| {
            json!({
                "id":c.id,"parent":c.parent,"key":c.key,"window":c.window,"visible":c.visible,
                "bounds":c.details.box_model.border_box,"clip":c.details.validation.clip
            })
        })
        .collect();
    report["query"]["schema"] = json!(scope.schema_version);
    report["query"]["matched"] = json!(scope.matched);
    report["query"]["components"] = json!(geometry);
    report["validation"] = json!({"enabled":validation.enabled,"pending":validation.pending,
        "logging_failed":validation.logging_error.is_some(),"issues":issues});
    Ok(())
}

fn bundle(
    lab: &mut Lab,
    target: &ComponentInspection,
    blocker: &str,
    dir: &Path,
    limit: usize,
) -> TestResult {
    let revision = lab.owner.borrow().core.snapshot().revision();
    let viewport = lab.ui.viewport();
    let mut report = json!({
        "fixture":"Connection Lab","node":lab.node.as_u64(),"field":"/frequency",
        "document":revision.instance().to_string(),"revision":revision.to_string(),
        "viewport":[viewport.width(),viewport.height()],"renderer":"CPU",
        "actions":["mount","open command palette","attempt frequency edit"],
        "expected_hz":512.5,"blocked":blocker,
        "target":{"path":target.path,"id":target.id,"window":target.window,"focused":target.focused,
            "bounds":target.details.box_model.border_box,"clip":target.details.validation.clip,"scale":target.view_scale},
        "query":{"depth":"subtree","limit":limit}
    });
    let outcome = (|| -> TestResult {
        report["zoom"] = json!(lab.ui.ui_settings().zoom()?.get());
        report["actual_hz"] = lab.field()?["native_value"].clone();
        let card = inspect(&lab.ui, &lab.card()?)?;
        let detail = details(lab, target, &card, limit, &mut report);
        let (panel, window) = images(&mut lab.ui, &card)?;
        let mut errors = Vec::new();
        for (name, result) in [("card", panel), ("window", window)] {
            match result.and_then(|image| save(dir, &format!("{name}.png"), &image)) {
                Ok(summary) => report[name] = summary,
                Err(error) => errors.push(format!("{name}: {error}")),
            }
        }
        if !errors.is_empty() {
            report["capture_error"] = json!(errors.join(", "));
            errors.insert(0, "Capture failed".into());
        }
        if let Err(error) = detail {
            errors.push(error.to_string());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(", ").into())
        }
    })();
    if let Err(error) = &outcome {
        report["error"] = json!(error.to_string());
    }
    std::fs::write(dir.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    outcome
}

pub(super) fn verify_bundle(
    lab: &mut Lab,
    target: &ComponentInspection,
    blocker: &str,
) -> TestResult {
    let base = std::env::var_os("STUDIO_UI_EVIDENCE");
    let mut dir = match &base {
        Some(path) => tempfile::tempdir_in(path)?,
        None => tempfile::tempdir()?,
    };
    let written = bundle(lab, target, blocker, dir.path(), 512);
    if base.is_some() || written.is_err() {
        eprintln!("Studio evidence in {}", dir.path().display());
        dir.disable_cleanup(true);
    }
    written?;
    let report: Value = serde_json::from_slice(&std::fs::read(dir.path().join("report.json"))?)?;
    assert_eq!(report["target"]["id"], target.id);
    assert_eq!(report["blocked"], blocker);
    assert_eq!(report["actual_hz"], 440.);
    for name in ["card.png", "window.png"] {
        assert!(std::fs::read(dir.path().join(name))?.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    Ok(())
}

#[test]
fn scoped_inspection_and_captures_are_repeatable() -> TestResult {
    let mut lab = Lab::new()?;
    let before = lab.ui.inspect();
    let card = inspect(&lab.ui, &lab.card()?)?;
    let editor = inspect(&lab.ui, &lab.frequency()?)?;
    assert!(
        scope(&lab.ui, &card, 1)
            .unwrap_err()
            .to_string()
            .contains("Truncated")
    );
    assert!(scope(&lab.ui, &card, 512)?.components.contains(&editor));
    assert!(one(&lab.ui, Selector::key("value")).is_err());
    assert_eq!(lab.ui.inspect(), before);
    let (a, b) = images(&mut lab.ui, &card)?;
    let (a, b) = (a?, b?);
    assert_eq!(b.region, [0., 0., 1280., 820.]);
    assert_ne!(a.region, b.region);
    let (c, d) = images(&mut lab.ui, &card)?;
    assert!(a.image == c?.image && b.image == d?.image);
    Ok(())
}

#[test]
fn capture_failure_is_reported_alongside_the_blocker() -> TestResult {
    let mut lab = Lab::new()?;
    let (target, blocker) = obstructed(&mut lab)?;
    for (failed, available) in [("window", "card"), ("card", "window")] {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir(dir.path().join(format!("{failed}.png")))?;
        let error = bundle(&mut lab, &target.record, &blocker, dir.path(), 512).unwrap_err();
        let report: Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("report.json"))?)?;
        assert_eq!(report["error"], error.to_string());
        assert!(
            report["capture_error"]
                .as_str()
                .is_some_and(|s| s.contains(failed))
        );
        assert_eq!(report["blocked"], blocker);
        assert!(dir.path().join(format!("{available}.png")).is_file());
    }
    let dir = tempfile::tempdir()?;
    let error = bundle(&mut lab, &target.record, &blocker, dir.path(), 1).unwrap_err();
    let report: Value = serde_json::from_slice(&std::fs::read(dir.path().join("report.json"))?)?;
    assert_eq!(report["error"], error.to_string());
    assert!(error.to_string().contains("Truncated"));
    assert_eq!(report["query"]["limit"], 1);
    assert_eq!(report["actual_hz"], 440.);
    Ok(())
}
