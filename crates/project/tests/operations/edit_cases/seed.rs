//! The project seed.
use super::*;
use perty_project::values::ProjectSeed;

#[test]
fn the_seed_is_set_kept_when_equal_and_absent_again_after_undo() {
    let (mut candidate, assets, _, _) = fixture();
    candidate.seed = None;
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let set = |core: &mut ApplicationCore, seed| {
        core.execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::SetProjectSeed(ProjectSeed::new(seed))),
        )
        .unwrap()
    };
    let result = set(&mut core, 7);
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(result.affected(), &[AffectedReference::Seed]);
    assert!(result.created().is_empty());
    let after = core.snapshot();
    let mut expected = before.document().candidate();
    expected.seed = Some(ProjectSeed::new(7));
    assert_eq!(after.document().data(), &expected);

    let equal = set(&mut core, 7);
    assert_unchanged(&core, &after, &equal);
    assert_compound_history_round_trip(&mut core, &before, &after);

    let _changed = set(&mut core, 8);
    let seed = core.snapshot().document().data().seed;
    assert_eq!(seed, Some(ProjectSeed::new(8)));
}
