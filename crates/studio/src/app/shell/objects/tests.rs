use super::*;

#[test]
fn modulation_follows_only_unambiguous_binding_transitions() -> Result<(), crate::document::Error> {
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
    assert_eq!(binding_transition(a, || vec![row(b)]), None);
    assert_eq!(binding_transition(free, || vec![row(a), row(b)]), None);
    Ok(())
}
