//! What pert-ui's development checks say about the shown layout.
use super::{
    RESULT, Reply, encoded, inspect,
    owner::Owner,
    request::{Check, Detail},
};
use pert_ui::{
    ComponentInspection, InspectValue, Runtime, Selector, SemanticRole, ValidationReport,
    ValidationSeverity,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Something wrong with the layout, and the controls it concerns.
struct Finding {
    code: String,
    error: bool,
    message: String,
    controls: Vec<ComponentInspection>,
}

pub(super) fn run(owner: &mut Owner, ui: &mut Runtime, request: &Check) -> Reply {
    owner.connected()?;
    super::input::settle(ui)?;
    let report = ui.validation_report();
    let main = ui.primary_window().id();
    let found = if report.enabled {
        findings(ui, &report)
    } else {
        Vec::new()
    };
    let errors = found.iter().filter(|finding| finding.error).count();
    let advisories = found.len() - errors;
    let issues = found
        .iter()
        .filter(|finding| finding.error || request.advisories);
    let mut body = json!({
        "revision": owner.app.revision()?,
        // A release build has no checks, and an empty list would then say nothing.
        "available": report.enabled,
        "pending": report.pending,
        "errors": errors,
        "advisories": advisories,
        "issues": [],
        "truncated": false,
    });
    let mut room = RESULT.saturating_sub(encoded(&body) + 24);
    let mut shown: Vec<Value> = Vec::new();
    for finding in issues {
        let controls = finding.controls.iter().take(CONTROLS).map(|component| {
            let mut item = inspect::describe(component, Detail::Summary, main);
            item.insert("target".into(), owner.issued.handle(component).into());
            item
        });
        let issue = json!({
            "code": finding.code,
            "error": finding.error,
            "message": finding.message.chars().take(MESSAGE).collect::<String>(),
            "controls": controls.collect::<Vec<_>>(),
        });
        if finding.controls.len() > CONTROLS || finding.message.chars().count() > MESSAGE {
            body["truncated"] = true.into();
        }
        let size = encoded(&issue) + 1;
        if size > room {
            body["truncated"] = true.into();
            break;
        }
        room -= size;
        // Only now, or an old handle would pass with bounds nobody was told.
        for component in finding.controls.iter().take(CONTROLS) {
            owner.issued.issue(component);
        }
        shown.push(issue);
    }
    body["issues"] = shown.into();
    Ok(body)
}

/// The most controls to describe for one issue.
const CONTROLS: usize = 8;
/// The most characters of one message.
const MESSAGE: usize = 300;

/// What pert-ui found, then controls that are cut off and texts that are shortened.
fn findings(ui: &Runtime, report: &ValidationReport) -> Vec<Finding> {
    let components: BTreeMap<_, _> = ui
        .native_windows()
        .iter()
        .flat_map(|window| inspect::select(ui, Selector::Window(window.id())))
        .map(|component| (component.id, component))
        .collect();
    let mut found: Vec<_> = report
        .issues
        .iter()
        .map(|issue| Finding {
            code: format!("{:?}", issue.code),
            error: issue.severity() == ValidationSeverity::Error,
            message: issue.message.clone(),
            controls: (issue.components.iter())
                .filter_map(|id| components.get(id).cloned())
                .collect(),
        })
        .collect();
    for component in components.values() {
        if cut_off(component, &components) {
            found.push(Finding {
                code: "CutOff".into(),
                error: true,
                message: "Part of the control is outside its window or container, and nothing scrolls to it".into(),
                controls: vec![component.clone()],
            });
        }
        if let Some(shown) = shortened(component) {
            found.push(Finding {
                code: "ShortenedText".into(),
                error: false,
                message: format!("Shows {shown}"),
                controls: vec![component.clone()],
            });
        }
    }
    found
}

/// Whether a control people use is partly outside what shows it, for good. What
/// scrolls or pans can bring it back, unless something inside that cuts it off.
fn cut_off(component: &ComponentInspection, all: &BTreeMap<u64, ComponentInspection>) -> bool {
    let details = &component.details;
    let used = details.validation.interactive;
    let Some([_, _, width, height]) = details.box_model.border_box.filter(|_| used) else {
        return false;
    };
    let seen = inspect::visible(component);
    let whole = seen.is_some_and(|[_, _, w, h]| {
        // Fractional layout leaves less than a pixel.
        width - w < 1. && height - h < 1.
    });
    if !component.visible || width * height <= 0. || whole {
        return false;
    }
    let mut below = component;
    while let Some(above) = below.parent.and_then(|id| all.get(&id)) {
        if moves(above) {
            return false;
        }
        // What is out of sight tells nothing about what cut it off.
        if seen.is_some() && clips(above, below) && !holds(above, component) {
            return true;
        }
        below = above;
    }
    true
}

/// Whether a component shows less of its child than is shown of itself.
fn clips(component: &ComponentInspection, child: &ComponentInspection) -> bool {
    let clip = |of: &ComponentInspection| of.details.validation.clip;
    match (clip(component), clip(child)) {
        (Some([x, y, w, h]), Some([cx, cy, cw, ch])) => {
            cx - x >= 1. || cy - y >= 1. || x + w - cx - cw >= 1. || y + h - cy - ch >= 1.
        }
        _ => false,
    }
}

/// Whether the whole of `inner` is within the bounds of `outer`.
fn holds(outer: &ComponentInspection, inner: &ComponentInspection) -> bool {
    let bounds = |of: &ComponentInspection| of.details.box_model.border_box;
    match (bounds(outer), bounds(inner)) {
        (Some([x, y, w, h]), Some([ix, iy, iw, ih])) => {
            x - ix < 1. && y - iy < 1. && ix + iw - x - w < 1. && iy + ih - y - h < 1.
        }
        _ => true,
    }
}

/// Whether content can be moved into view inside a component.
fn moves(component: &ComponentInspection) -> bool {
    let scrolls = ["scroll_x", "scroll_y", "pan_x", "pan", "zoom"];
    let properties = &component.details.properties;
    scrolls.iter().any(|name| properties.contains_key(*name))
        || (component.details.semantics.as_ref())
            .is_some_and(|semantics| semantics.role == SemanticRole::ScrollArea)
}

/// What a visible text shows, if it ends in an ellipsis for lack of room.
fn shortened(component: &ComponentInspection) -> Option<Value> {
    let properties = &component.details.properties;
    inspect::visible(component)?;
    (properties.get("truncated") == Some(&InspectValue::Bool(true)))
        .then(|| properties.get("shown").map(inspect::plain))
        .flatten()
}

#[cfg(test)]
mod tests;
