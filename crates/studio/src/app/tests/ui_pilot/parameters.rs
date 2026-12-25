//! Map native field addresses to both mounted oscillator presentations.
use super::*;
use perty_project::authoring::{
    parameter_domains::{self, ParameterDomain},
    presentation::{self, Tier},
};
use serde_json::Value;

struct Controls {
    card: Target,
    inspector: Target,
}

fn controls(lab: &Lab, d: &ParameterDomain) -> Checked<Controls> {
    let key = d.path.strip_prefix('/').ok_or("Missing field path")?;
    let row = format!(
        "inspect-module-node-{}/parameters{}",
        lab.node.as_u64(),
        d.path
    );
    let item = child(&lab.ui, &lab.root, &row)?;
    let (container, part, inspector_part) = match d.path {
        "/waveform" => ("waveform-editor", "editor", "select"),
        _ if !d.choices()?.is_empty() => (key, "select", "select"),
        _ => (key, "value", "value"),
    };
    let cell = child(&lab.ui, &lab.card()?, container)?;
    let card = lab.target(child(&lab.ui, &cell, part)?)?;
    let inspector = lab.target(child(&lab.ui, &item, inspector_part)?)?;
    assert_ne!(card.widget, inspector.widget);
    Ok(Controls { card, inspector })
}

fn expanded() -> Checked<Lab> {
    let mut lab = Lab::new()?;
    // Give virtual rows room to mount before measuring their original points.
    lab.ui.set_viewport(Viewport::new(1280., 1700., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.inspect_module()?;
    let module = presentation::module("oscillator").ok_or("Missing oscillator")?;
    for (index, group) in module.groups.iter().enumerate() {
        if group.tier != Tier::Advanced {
            continue;
        }
        let section = child(&lab.ui, &lab.card()?, &format!("group-{index}"))?;
        let state = inspect(&lab.ui, &section)?
            .details
            .semantics
            .ok_or("Group semantics")?;
        assert_eq!(state.expanded, Some(false), "{}", group.title);
        let path = format!("/{}", group.fields.first().ok_or("Empty group")?.key);
        let d = parameter_domains::field(module.variant, &path).ok_or("Missing domain")?;
        let before = lab.target(child(
            &lab.ui,
            &lab.card()?,
            d.path.trim_start_matches('/'),
        )?)?;
        assert!(!before.record.visible);
        assert!(ready(&lab.ui, &before).is_err());
        ready(&lab.ui, &lab.target(section.clone())?)?;
        let mut driver = Driver::new(&mut lab.ui);
        driver.click(&section)?;
        driver.settle()?;
        assert!(ready(&lab.ui, &before).is_err());
        ready(&lab.ui, &controls(&lab, d)?.card)?;
    }
    Ok(lab)
}

fn read(lab: &Lab, d: &ParameterDomain) -> Checked<Value> {
    let value = lab
        .owner
        .borrow()
        .read_field(lab.node, d.path)
        .map_err(|e| e as Box<dyn std::error::Error>)?;
    assert_eq!(value["variant"], d.variant);
    assert_eq!(value["path"], d.path);
    Ok(value)
}

pub(super) fn shown(target: &Target) -> Checked<&SemanticValue> {
    target
        .record
        .details
        .semantics
        .as_ref()
        .and_then(|s| s.value.as_ref())
        .ok_or_else(|| format!("Missing value at {:?}", target.record.path).into())
}

fn number(lab: &mut Lab, d: &ParameterDomain) -> TestResult {
    let low = d.minimum.ok_or("Missing travel minimum")?;
    let high = d.maximum.ok_or("Missing travel maximum")?;
    let initial = read(lab, d)?;
    assert_eq!(
        initial["native_value"], initial["default_value"],
        "Unexpected initial value for {}",
        d.path
    );
    let end = if initial["display_value"].as_f64() == Value::from(low).as_f64() {
        high
    } else {
        low
    };
    let text = end.to_string();
    let expected = d.display_token_to_native(&text)?;
    let pair = controls(lab, d)?;
    ready(&lab.ui, &pair.inspector)?;
    edit(&mut lab.ui, &pair.card, &text)?;
    let after = read(lab, d)?;
    assert_ne!(initial["native_value"], after["native_value"]);
    assert_eq!(after["native_value"].as_f64(), Some(expected.parse()?));
    assert_eq!(after["display_value"].as_f64(), Value::from(end).as_f64());
    let pair = controls(lab, d)?;
    assert_eq!(
        shown(&pair.card)?,
        &SemanticValue::Text(text.clone()),
        "{}",
        d.path
    );
    assert_eq!(
        pair.inspector
            .record
            .details
            .properties
            .get("display_value"),
        Some(&InspectValue::Text(text)),
        "{}",
        d.path
    );
    Ok(())
}

#[test]
fn registered_oscillator_controls_follow_native_and_display_values() -> TestResult {
    let mut lab = expanded()?;
    let mut checked = 0;
    for d in parameter_domains::fields("oscillator") {
        if d.native_bounds.is_some() {
            number(&mut lab, d).map_err(|e| format!("{}: {e}", d.path))?;
            checked += 1;
        }
    }
    assert_eq!(checked, 13);
    Ok(())
}

#[test]
fn choices_round_trip_by_native_token() -> TestResult {
    let mut lab = expanded()?;
    let mut checked = 0;
    for d in parameter_domains::fields("oscillator").filter(|d| d.native_bounds.is_none()) {
        let choices = d.choice_options()?;
        assert!(!choices.is_empty(), "No options for {}", d.path);
        for (index, option) in choices.iter().enumerate() {
            let wave = d.path == "/waveform";
            if index > 0 {
                let pair = controls(&lab, d)?;
                if wave {
                    ready(&lab.ui, &pair.card)?;
                    lab.ui.focus(&pair.card.widget)?;
                    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
                } else {
                    ready(&lab.ui, &pair.inspector)?;
                    let mut driver = Driver::new(&mut lab.ui);
                    driver.click(&pair.inspector.widget)?;
                    driver.key(KeyCode::ArrowDown)?;
                    driver.key(KeyCode::Enter)?;
                }
                Driver::new(&mut lab.ui).settle()?;
            }
            let pair = controls(&lab, d)?;
            assert_eq!(read(&lab, d)?["native_value"], option.value, "{}", d.path);
            let selected = |value: &SemanticValue| matches!(value,SemanticValue::Choice{label:Some(text),..} if *text==option.label);
            if wave {
                assert_eq!(
                    shown(&pair.card)?,
                    &SemanticValue::Text(option.label.clone())
                );
            } else {
                assert!(selected(shown(&pair.card)?), "{}", d.path);
            }
            assert!(selected(shown(&pair.inspector)?), "{}", d.path);
            checked += 1;
        }
    }
    assert_eq!(checked, 11);
    Ok(())
}
