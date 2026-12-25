//! The native socket table agrees with the owned-patch renderer and parameter register.
use std::collections::BTreeSet;

use perty_project::authoring::{
    parameter_domains,
    presentation::{self, PortDirection, PortPresentation, PortType},
};

/// The `(Variant(_) | …, "port", SignalDomain::…)` patterns of a match.
fn patterns(source: &str) -> Vec<(Vec<String>, String, Option<String>)> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find("NodeDefinition::") {
        let mut variants = Vec::new();
        let mut text = &rest[start..];
        while let Some(after) = text.strip_prefix("NodeDefinition::") {
            let end = after.find('(').unwrap();
            variants.push(after[..end].to_owned());
            text = after[end..].trim_start_matches("(_)").trim_start();
            match text.strip_prefix('|') {
                Some(next) => text = next.trim_start(),
                None => break,
            }
        }
        let tail = text.trim_start_matches(',').trim_start();
        if let Some(quoted) = tail.strip_prefix('"') {
            let end = quoted.find('"').unwrap();
            let port = quoted[..end].to_owned();
            let after = quoted[end + 1..].trim_start_matches(',').trim_start();
            let domain = after.strip_prefix("SignalDomain::").map(|d| {
                d.split(|c: char| !c.is_alphanumeric())
                    .next()
                    .unwrap()
                    .to_owned()
            });
            found.push((variants, port, domain));
        }
        rest = &rest[start + "NodeDefinition::".len()..];
    }
    found
}

/// `LadderFilter` as the register spells it, `ladder_filter`.
fn snake(variant: &str) -> String {
    let mut out = String::new();
    for (index, c) in variant.chars().enumerate() {
        if c.is_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn has(variant: &str, key: &str, direction: PortDirection) -> Option<&'static PortPresentation> {
    presentation::ports(variant)
        .iter()
        .find(|port| port.key == key && port.direction == direction)
}

#[test]
fn the_owned_patch_renderer_reads_only_declared_sockets() {
    let source = include_str!("../../render/src/owned_patch/cables.rs");
    let inputs = &source[source.find("let port = match (&target.definition").unwrap()..];
    let inputs = &inputs[..inputs.find("Some(port)").unwrap()];
    let outlets = include_str!("../../render/src/owned_patch/sockets.rs");
    let mut checked = 0;
    for (variants, key, domain) in patterns(inputs) {
        for variant in variants {
            let variant = snake(&variant);
            let port = has(&variant, &key, PortDirection::Input)
                .unwrap_or_else(|| panic!("{variant} has no input {key}"));
            let audio = domain.as_deref() == Some("Audio");
            assert_eq!(port.signal == PortType::Audio, audio, "{variant} {key}");
            checked += 1;
        }
    }
    for (variants, key, _) in patterns(outlets) {
        for variant in variants {
            let variant = snake(&variant);
            assert!(
                has(&variant, &key, PortDirection::Output).is_some(),
                "{variant} has no output {key}"
            );
            checked += 1;
        }
    }
    assert!(checked > 60, "{checked}");
}

#[test]
fn texts_fit_and_modulated_fields_exist() {
    for (variant, ports) in presentation::all_ports() {
        let mut names = BTreeSet::new();
        for port in ports {
            let at = format!("{variant} {}", port.key);
            assert!(!port.name.is_empty() && !port.short_name.is_empty(), "{at}");
            // A short name labels a socket beside the card's controls.
            assert!(port.short_name.chars().count() <= 11, "{at}");
            assert!(port.description.ends_with('.'), "{at}");
            assert!(names.insert(port.name), "{at} repeats a name");
            if let Some(field) = port.parameter {
                assert_eq!(port.direction, PortDirection::Input, "{at}");
                assert_ne!(port.signal, PortType::Audio, "{at}");
                assert!(
                    parameter_domains::fields(variant).any(|domain| domain.path == field),
                    "{at} modulates {field}, which {variant} does not have"
                );
            }
        }
    }
}
