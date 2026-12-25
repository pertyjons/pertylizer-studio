use super::*;
#[test]
fn every_presented_module_has_a_creation_preset() {
    for module in perty_project::authoring::presentation::modules() {
        factory(module.variant, Some(1.try_into().unwrap()))
            .unwrap_or_else(|e| panic!("{}: {e}", module.variant));
    }
}

#[test]
fn analysis_picker_explains_the_destination_before_creation() {
    let items = super::super::catalogue(&[]);
    for (key, destination) in [
        ("signal_monitor", "Voice patch"),
        ("level_meter", "End of channel insert chain"),
        ("oscilloscope", "End of channel insert chain"),
        ("spectrum_analyzer", "End of channel insert chain"),
    ] {
        let item = items.iter().find(|item| item.key == key).unwrap();
        assert_eq!(item.kind.as_deref(), Some("Analysis"));
        assert!(item.detail.as_deref().unwrap().starts_with(destination));
    }
}
