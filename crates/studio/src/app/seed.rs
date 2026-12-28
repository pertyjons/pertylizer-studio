//! The project seed, which decides how notes play by chance.
use perty_project::{
    authoring::{operations::ProjectOperation, revision::ProjectSnapshot},
    values::ProjectSeed,
};

/// Any number serves. The identity of each note makes its draws differ.
const FIRST: ProjectSeed = ProjectSeed::new(1);

/// What an edit must begin with when it brings the first note probability, Note Grid or
/// Script into use. New projects have no seed, and none of them plays without one.
pub(super) fn missing(snapshot: &ProjectSnapshot) -> Option<ProjectOperation> {
    let seed = snapshot.document().data().seed;
    seed.is_none()
        .then_some(ProjectOperation::SetProjectSeed(FIRST))
}
