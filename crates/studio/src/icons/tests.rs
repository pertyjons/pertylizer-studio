use super::*;

#[test]
fn every_role_uses_a_pertylizer_glyph() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let icons = Icons::register(&ui)?;
    for module in perty_project::authoring::presentation::modules() {
        assert!(
            icons.modules.contains_key(module.variant),
            "{}",
            module.variant
        );
    }
    let mut categories = Vec::new();
    for category in Category::ALL {
        let glyph = icons.category(category);
        assert_ne!(glyph, icons.synth_module, "{category:?}");
        assert!(!categories.contains(&glyph), "{category:?}");
        categories.push(glyph);
    }
    for role in Icon::ALL {
        assert!(ROLES.iter().any(|(mapped, _)| mapped == role), "{role:?}");
    }
    Ok(())
}
