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

fn slots(values: [f32; 8]) -> impl Iterator<Item = (ControlIndex, ParameterValue)> {
    let controls = hot::controls(NodeKindId::Eq)
        .iter()
        .map(|spec| spec.control);
    controls.zip(values.map(|value| ParameterValue::new(value).unwrap()))
}

#[test]
fn a_moved_parameter_gives_the_record_of_that_setting() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let settings = eq_settings();
    let mut values = [
        settings.high_frequency.as_f32(),
        settings.high_gain.as_f32(),
        settings.low_frequency.as_f32(),
        settings.low_gain.as_f32(),
        settings.mid_frequency.as_f32(),
        settings.mid_gain.as_f32(),
        settings.mid_q.as_f32(),
        settings.mix.as_f32(),
    ];
    let resting = hot::eq(settings, rate);
    assert_eq!(hot::record(&resting, rate, slots(values)), None);
    values[4] = 2_000.0;
    let mut expected = settings;
    expected.mid_frequency = crate::quantities::Hertz::new(2_000.0).unwrap();
    let moving = slots(values);
    let mut found = None;
    assert_eq!(
        count_allocs(|| found = hot::record(&resting, rate, moving)),
        0
    );
    assert_eq!(found, Some(hot::eq(expected, rate)));
    // Far outside, it stays a filter.
    values[4] = 1e9;
    let Some(PreparedNode::Eq { sections, .. }) = hot::record(&resting, rate, slots(values)) else {
        panic!("a record");
    };
    let all = [&sections.low[..], &sections.mid, &sections.high].concat();
    assert!(all.iter().all(|value| value.is_finite()));
}
