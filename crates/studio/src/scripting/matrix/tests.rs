use super::*;

/// A slot field's new value updates, adds or drops its route, and the
/// list stays in matrix and slot order.
#[test]
fn following_a_slot_field_keeps_the_list_in_order() -> Result<(), Error> {
    let id = |n: u64| -> Result<NodeId, Error> {
        Ok(serde_json::from_value(serde_json::json!(n.to_string()))?)
    };
    let (first, second) = (id(70)?, id(5)?);
    let at = |n: u8| ModMatrixPosition::try_from(n);
    let (p0, p1, p4) = (at(0)?, at(1)?, at(4)?);
    let order = [first, second];
    let mut list = Vec::new();
    let lfo = serde_json::json!({"signal": {"node": "60", "port": "out"}});
    let cutoff = serde_json::json!({"node": "43", "parameter": {"native": "cutoff"}});
    follow(&mut list, &order, second, p0, End::Source, &lfo)?;
    follow(&mut list, &order, first, p4, End::Destination, &cutoff)?;
    follow(
        &mut list,
        &order,
        first,
        p1,
        End::Source,
        &serde_json::json!({"macro": "mod_wheel"}),
    )?;
    let slots = |list: &[RouteEnds]| list.iter().map(|r| (r.matrix, r.slot)).collect::<Vec<_>>();
    assert_eq!(slots(&list), [(first, p1), (first, p4), (second, p0)]);
    assert_eq!(list[1].field(), Some((id(43)?, "cutoff".to_owned())));
    // A Script parameter is named as its card keys the dial.
    let script = RouteEnds {
        destination: Some(serde_json::from_value(
            serde_json::json!({"node": "70", "parameter": {"script": "3"}}),
        )?),
        ..list[1].clone()
    };
    assert_eq!(script.field(), Some((id(70)?, "parameters-3".to_owned())));
    assert_eq!(list[2].socket(), Some((id(60)?, "out")));
    assert_eq!(list[0].socket(), None);
    follow(
        &mut list,
        &order,
        first,
        p1,
        End::Source,
        &serde_json::Value::Null,
    )?;
    assert_eq!(slots(&list), [(first, p4), (second, p0)]);
    // A value that is no source is an error, not an empty end.
    assert!(
        follow(
            &mut list,
            &order,
            second,
            p0,
            End::Source,
            &serde_json::json!(3)
        )
        .is_err()
    );
    assert_eq!(slots(&list), [(first, p4), (second, p0)]);
    Ok(())
}
