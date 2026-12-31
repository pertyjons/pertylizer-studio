use super::hot;
use crate::{
    ir::NodeId,
    node::{
        NodeKindId, PrepareContext,
        kernels::{ControlIndex, PreparedNode},
        tests::every_kind,
    },
    quantities::{ParameterValue, SampleRate},
    tests::render_allocation::count_allocs,
};
use std::time::Instant;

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

/// What it would cost to drive any node this way: its whole preparation, once each quantum.
#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn what_a_preparation_costs() {
    const ROUNDS: u32 = 2_000;
    let rate = SampleRate::new(48_000.0).unwrap();
    println!("a prepared record is {} bytes", size_of::<PreparedNode>());
    let ir = crate::ir::GraphIr::builder().build().unwrap();
    let mut rows = Vec::new();
    for kind in every_kind() {
        let mut sampler_maps = Vec::new();
        let mut context = PrepareContext {
            base_rate: rate,
            rate,
            ir: &ir,
            samples: &[],
            plan: crate::plan::PlanId::FILL,
            tuning: None,
            sampler_maps: &mut sampler_maps,
        };
        let name = format!("{kind:?}");
        let name = name[..name.find([' ', '{', '(']).unwrap_or(name.len())].to_owned();
        if crate::node::prepare(NodeId::new(0), kind, &mut context).is_err() {
            println!("refused here: {name}");
            continue;
        }
        let allocations = count_allocs(|| {
            let _ = std::hint::black_box(crate::node::prepare(NodeId::new(0), kind, &mut context));
        });
        let start = Instant::now();
        for _ in 0..ROUNDS {
            let _ = std::hint::black_box(crate::node::prepare(
                NodeId::new(0),
                std::hint::black_box(kind),
                &mut context,
            ));
        }
        let time = start.elapsed().as_nanos() / u128::from(ROUNDS);
        rows.push((time, name, allocations));
    }
    rows.sort();
    for (time, name, allocations) in &rows {
        println!("{time:>7} ns  {allocations} allocations  {name}");
    }
}
