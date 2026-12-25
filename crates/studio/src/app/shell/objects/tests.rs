use super::*;

#[test]
fn a_mod_grid_stays_selected_when_its_tracks_change() -> Result<(), crate::document::Error> {
    let graph = GraphId::try_from(1)?;
    let free = Object::Modulation(graph, None);
    let a = Object::Modulation(graph, Some(TrackId::try_from(2)?));
    let b = Object::Modulation(graph, Some(TrackId::try_from(3)?));
    let row = |target| Item {
        target,
        caption: String::new(),
    };
    assert_eq!(binding_transition(a, || vec![row(free)]), Some(row(free)));
    assert_eq!(binding_transition(free, || vec![row(b)]), Some(row(b)));
    assert_eq!(binding_transition(a, || vec![row(b)]), Some(row(b)));
    assert_eq!(
        binding_transition(free, || vec![row(a), row(b)]),
        Some(row(a))
    );
    assert_eq!(binding_transition(a, Vec::new), None);

    // A pattern owns its binding, so another pattern's binding is not followed.
    let pattern = |id| PatternId::try_from(id).map(|id| Object::NoteFx(id, None, graph));
    let (first, second) = (pattern(4)?, pattern(5)?);
    let unbound = Object::UnboundGrid(graph);
    assert_eq!(binding_transition(first, || vec![row(second)]), None);
    assert_eq!(
        binding_transition(first, || vec![row(unbound)]),
        Some(row(unbound))
    );
    assert_eq!(
        binding_transition(unbound, || vec![row(first), row(second)]),
        None
    );
    Ok(())
}
