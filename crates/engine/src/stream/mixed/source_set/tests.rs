use super::*;
use crate::host::issue_capture_source_generation;

#[test]
fn source_binding_rejects_duplicates_and_an_outsider() {
    let first = issue_capture_source_generation().unwrap();
    let second = issue_capture_source_generation().unwrap();
    let outsider = issue_capture_source_generation().unwrap();
    assert_eq!(
        MixedSourceSet::prepare(first, first).unwrap_err(),
        MixedSourceSetError::Duplicate
    );
    let bound = MixedSourceSet::prepare(first, second).unwrap();
    assert_eq!(bound.resolve(first), Ok(MixedBoundSource::First));
    assert_eq!(bound.resolve(second), Ok(MixedBoundSource::Second));
    assert_eq!(bound.resolve(outsider), Err(MixedSourceSetError::Unbound));
    assert_eq!(bound.generation(MixedBoundSource::First), first);
    assert_eq!(bound.generation(MixedBoundSource::Second), second);
    assert_eq!(MixedSourceSet::MAX_SCOPES, 32);
}
