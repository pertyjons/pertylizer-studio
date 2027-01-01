use super::*;

#[test]
fn outputs_past_the_layout_are_refused_where_they_are_written() {
    let refused = |source, slots| {
        refused_outputs(source, slots)
            .into_iter()
            .map(|d| (d.span.start, d.message))
            .collect::<Vec<_>>()
    };
    assert!(refused("out = 1", OutputSlots::ONE).is_empty());
    assert!(refused("out1 = 1", OutputSlots::ONE).is_empty());
    let found = refused("out1 = 1\nout3 = 1", OutputSlots::ONE);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 9);
    assert!(found[0].1.contains("`out3`"));
    let stereo = "out.left = 1\nout.right = 1";
    assert_eq!(refused(stereo, OutputSlots::ONE).len(), 1);
    assert!(refused(stereo, OutputSlots::STEREO).is_empty());
}
