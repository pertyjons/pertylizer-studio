//! Consumer-side inventory of V2 descriptors. No second catalogue in Studio.
use super::*;
use crate::scripting::script_tests::{DEPTH, OFFSET, Project, key};
use perty_project::authoring::parameter_domains::ParameterDomain;

// Only these references have neither numeric travel nor a closed list of
// choices. Compare the entire set so a missing endpoint also fails.
fn references() -> BTreeSet<(&'static str, String)> {
    let mut expected = BTreeSet::from([
        ("sampler", "/map".to_owned()),
        ("compressor", "/detector_source".to_owned()),
        ("noise_gate", "/detector_source".to_owned()),
        ("vocoder", "/detector_source".to_owned()),
        ("convolver", "/source".to_owned()),
        ("granular_osc", "/source".to_owned()),
        ("wavetable_oscillator", "/source".to_owned()),
    ]);
    for end in ["source", "destination"] {
        expected.insert(("mod_matrix", format!("/slots/0/{end}")));
    }
    expected
}

fn check(domain: &ParameterDomain, position: usize, descriptor: &Value) -> Result<(), Error> {
    let at = format!("{}{}", domain.variant, domain.path);
    for name in [
        "variant",
        "path",
        "native_bounds",
        "minimum",
        "maximum",
        "native_unit",
        "display_unit",
        "upper_exclusive",
        "choices",
        "default_value",
        "native_value",
        "probe_refusals",
    ] {
        assert!(descriptor.get(name).is_some(), "{at} missing {name}");
    }
    assert_eq!(descriptor["variant"], domain.variant, "{at}");
    assert_eq!(descriptor["native_unit"], domain.native_unit, "{at}");
    assert_eq!(descriptor["display_unit"], domain.display_unit, "{at}");
    assert_eq!(descriptor["minimum"].as_f64(), domain.minimum, "{at}");
    assert_eq!(descriptor["maximum"].as_f64(), domain.maximum, "{at}");
    assert_eq!(
        descriptor["upper_exclusive"], domain.upper_exclusive,
        "{at}"
    );
    assert_eq!(
        descriptor["probe_refusals"],
        json!(domain.probe_refusals),
        "{at}"
    );
    let choices = domain.choices()?;
    assert_eq!(
        descriptor["choices"],
        serde_json::to_value(&choices)?,
        "{at}"
    );
    assert_eq!(
        descriptor["native_bounds"],
        serde_json::to_value(domain.native_bounds)?,
        "{at}"
    );
    match (domain.native_bounds, domain.minimum, domain.maximum) {
        (Some(bounds), Some(low), Some(high)) => {
            assert!(
                bounds.minimum.is_finite()
                    && bounds.maximum.is_finite()
                    && bounds.minimum <= bounds.maximum,
                "{at}"
            );
            assert!(
                low <= high && !domain.native_unit.is_empty() && !domain.display_unit.is_empty(),
                "{at}"
            );
            assert!(descriptor["display_value"].is_number(), "{at}");
        }
        (None, None, None) => {
            assert!(!domain.upper_exclusive, "{at}");
        }
        _ => return Err(format!("Incomplete bounds for {at}").into()),
    }
    if let Some(token) = domain.default_at(position) {
        assert_eq!(
            descriptor["default_value"],
            serde_json::from_str::<Value>(token)?,
            "{at}"
        );
    } else {
        assert_eq!(at, "sampler/map");
        assert!(descriptor["default_value"].is_null());
    }
    Ok(())
}

pub(super) fn script_fixture() -> Result<Project, Error> {
    Project::with(format!(
        "{DEPTH}\n{OFFSET}\nparam fixed = 1 [1, 1] \"Fixed\"\nsrc cut = flt-1.cutoff\nout1 = cut * depth + offset + fixed"
    ))
}

fn declarations() -> Result<Vec<Value>, Error> {
    let fixture = script_fixture()?;
    let script = fixture.script(fixture.script)?;
    let fields = ParameterOwner::Script {
        definition: &script,
        hosted: false,
    }
    .descriptors()?;
    assert_eq!(fields.len(), 3);
    for (name, low, high, default) in [
        ("depth", 0., 1., 0.5),
        ("offset", -1., 1., 0.),
        ("fixed", 1., 1., 1.),
    ] {
        let id = script
            .parameters()
            .get(&key(name)?)
            .ok_or("Missing Script reservation")?;
        let path = format!("/parameters/{}", id.as_u16());
        let field = fields
            .iter()
            .find(|f| f["path"] == path)
            .ok_or_else(|| format!("Missing {name}"))?;
        assert_eq!(field["name"], name);
        assert_eq!(field["native_minimum"], low);
        assert_eq!(field["native_maximum"], high);
        assert_eq!(field["default_value"], default);
        assert!(field["display_unit"].is_string() && field["native_unit"].is_string());
    }
    Ok(fields)
}

#[test]
fn inventory_matches_the_complete_register_and_dynamic_declarations() -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    let mut found = BTreeSet::new();
    let mut inventory = Vec::new();
    let mut missing = references();
    let mut numeric = 0;
    let mut selectors = 0;
    let mut options = 0;
    for (variant, configuration) in cases() {
        let node = definition(variant, &configuration)?;
        for descriptor in ParameterOwner::Native(&node).descriptors()? {
            let path = descriptor["path"].as_str().ok_or("Missing path")?;
            let (domain, position) = parameter_domains::at(variant, path)
                .ok_or_else(|| format!("Unregistered {variant}{path}"))?;
            assert!(
                found.insert((variant, path.to_owned())),
                "Duplicate {variant}{path}"
            );
            seen.insert((variant, domain.path));
            check(domain, position, &descriptor)?;
            let choices = descriptor["choices"]
                .as_array()
                .ok_or("Missing choice list")?;
            if domain.native_bounds.is_some() {
                numeric += 1;
            } else if choices.is_empty() {
                assert!(
                    missing.remove(&(variant, path.to_owned())),
                    "{variant}{path} missing bounds or choices"
                );
            }
            if !choices.is_empty() {
                selectors += 1;
                options += choices.len();
            }
            let coverage = if variant == "oscillator" {
                "card and tree"
            } else {
                "outside full-workspace oscillator pilot"
            };
            inventory.push(json!({"descriptor":descriptor,"has_default":domain.default_at(position).is_some(),"pilot_scope":coverage}));
        }
    }
    for domain in REGISTER {
        assert!(
            seen.contains(&(domain.variant, domain.path)),
            "Missing {}{}",
            domain.variant,
            domain.path
        );
    }
    assert_eq!(seen.len(), REGISTER.len());
    assert!(missing.is_empty(), "Expected reference fields: {missing:?}");
    assert_eq!(
        (numeric, selectors, options),
        (460, 89, 300),
        "Review the UI-011 inventory when the register changes"
    );
    let scripts = declarations()?;
    if let Some(path) = std::env::var_os("STUDIO_UI_EVIDENCE") {
        let mut file = tempfile::Builder::new()
            .prefix("parameters-")
            .suffix(".json")
            .tempfile_in(path)?;
        serde_json::to_writer_pretty(
            &mut file,
            &json!({
                "native":inventory,"script_fixture":scripts,
                "script_coverage":"Root declarations only. The separate interaction report records results when generated."
            }),
        )?;
        let (_, path) = file.keep()?;
        eprintln!("Parameter inventory in {}", path.display());
    }
    Ok(())
}
