use super::*;
use perty_core::units::DeviceSampleRate;
use perty_render::owned_patch::jobs::inspect_arrangement;

#[test]
fn every_example_plays_in_full() -> Result<(), Error> {
    for example in EXAMPLES {
        let workspace = crate::document::Workspace::new()?;
        let document = workspace.detached(example.load()?)?;
        let missing = inspect_arrangement(&document.snapshot(), DeviceSampleRate::DVD_QUALITY)
            .map_err(|error| format!("{}: {error}", example.name))?;
        assert_eq!(missing, None, "{}", example.name);
    }
    Ok(())
}
