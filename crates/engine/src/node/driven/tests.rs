use super::hot;
use crate::{
    node::{
        NodeKindId,
        kernels::{ControlIndex, PreparedNode},
        tests::every_kind,
    },
    quantities::{ParameterValue, SampleRate},
    tests::render_allocation::count_allocs,
};

fn eq_settings() -> crate::inserts::EqSettings {
    let kinds = every_kind();
    let found = kinds.iter().find_map(|kind| match kind {
        crate::ir::IrNodeKind::Eq { settings } => Some(*settings),
        _ => None,
    });
    found.unwrap()
}

fn slots(values: [f32; 25]) -> impl Iterator<Item = (ControlIndex, ParameterValue)> {
    let controls = hot::controls(NodeKindId::Eq)
        .iter()
        .map(|spec| spec.control);
    controls.zip(values.map(|value| ParameterValue::new(value).unwrap()))
}

#[test]
fn a_moved_parameter_gives_the_record_of_that_setting() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let settings = eq_settings();
    let mut values = [0.0_f32; 25];
    for i in 0..6 {
        values[i] = if settings.bands[i].enabled { 1.0 } else { 0.0 };
        values[6 + i] = settings.bands[i].frequency.as_f32();
        values[12 + i] = settings.bands[i].gain.as_f32();
        values[18 + i] = settings.bands[i].q.as_f32();
    }
    values[24] = settings.output_trim.as_f32();
    let resting = PreparedNode::Eq { settings, rate };
    assert_eq!(hot::record(&resting, rate, slots(values)), None);
    // Move band 3 frequency (index 6 + 2 = 8).
    values[8] = 2_000.0;
    let mut expected = settings;
    expected.bands[2].frequency = crate::quantities::Hertz::new(2_000.0).unwrap();
    let moving = slots(values);
    let mut found = None;
    assert_eq!(
        count_allocs(|| found = hot::record(&resting, rate, moving)),
        0
    );
    assert_eq!(
        found,
        Some(PreparedNode::Eq {
            settings: expected,
            rate
        })
    );
    // Far outside, it clamps to the kernel's admitted range and produces finite sections.
    values[8] = 1e9;
    let Some(PreparedNode::Eq {
        settings: clamped, ..
    }) = hot::record(&resting, rate, slots(values))
    else {
        panic!("a record");
    };
    let stages = perty_core::eq::band_sections(
        perty_core::eq::EqBandSpec {
            enabled: true,
            shape: clamped.bands[2].shape,
            frequency_hz: f64::from(clamped.bands[2].frequency.as_f32()),
            gain_db: f64::from(clamped.bands[2].gain.as_f32()),
            q: f64::from(clamped.bands[2].q.as_f32()),
        },
        f64::from(rate.as_f32()),
    );
    assert!(stages.iter().all(|stage| stage.is_finite()));
}
