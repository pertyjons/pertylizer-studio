use super::*;
use pert_ui::{ColorRole, OpaqueColor, Palette};

#[test]
fn category_accents_stand_out_in_both_modes() -> Result<(), Box<dyn std::error::Error>> {
    for (mode, palette) in [("dark", Palette::dark()), ("light", Palette::light())] {
        let text = palette.color(ColorRole::OnSurface);
        let dark = is_dark(palette.color(ColorRole::Surface), text);
        assert_eq!(dark, mode == "dark");
        for category in Category::ALL {
            let accent = accent(category, dark);
            for role in [ColorRole::Surface, ColorRole::SurfaceContainer] {
                let ratio = contrast(accent, palette.color(role))?;
                assert!(ratio >= 3.0, "{category:?} {mode} {role:?}: {ratio:.2}");
            }
            // The title stays readable on its tint.
            let tint = palette
                .color(ColorRole::SurfaceContainer)
                .mix(accent, TITLE_TINT)?;
            let ratio = contrast(text, tint)?;
            assert!(ratio >= 4.5, "{category:?} {mode} title: {ratio:.2}");
        }
    }
    Ok(())
}

fn contrast(a: Color, b: Color) -> Result<f32, Box<dyn std::error::Error>> {
    Ok(OpaqueColor::try_from(a)?.contrast_ratio(OpaqueColor::try_from(b)?))
}
