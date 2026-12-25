//! Keeps controls in step with the document.
use super::*;
use pert_ui::RuntimeError;

/// Brings a control to a value the document already holds.
pub(crate) type FieldSync = Rc<Follow>;
pub(crate) type Follow = dyn Fn(&Value) -> Result<(), RuntimeError>;

pub(super) struct Follower {
    pub(super) node: NodeId,
    pub(super) path: String,
    pub(super) sync: std::rc::Weak<Follow>,
}

/// Brings the controls on one field to the document's value.
pub(crate) fn follow_field(owner: &RefCell<Song>, node: NodeId, path: &str) -> Result<(), Error> {
    let followers = owner.borrow().followers(node, Some(path));
    follow(owner, node, followers)
}

/// Brings every control on a node to the document's values.
pub(crate) fn follow_node(owner: &RefCell<Song>, node: NodeId) -> Result<(), Error> {
    let followers = owner.borrow().followers(node, None);
    follow(owner, node, followers)
}

/// Undoes a committed edit whose views could not follow it.
pub(crate) fn restore(
    song: &mut Song,
    revision: perty_project::authoring::revision::ProjectRevision,
) -> Result<(), Error> {
    use perty_project::authoring::operations::HistoryDirection;
    song.core
        .change_history(revision.expected(), HistoryDirection::Undo)?;
    song.rejected = song.core.next_redo()?;
    Ok(())
}

fn follow(
    owner: &RefCell<Song>,
    node: NodeId,
    followers: Vec<(String, FieldSync)>,
) -> Result<(), Error> {
    if followers.is_empty() {
        return Ok(());
    }
    let values = owner.borrow().module_values(node)?;
    // One refusing control must not leave the others behind.
    let mut refused = None;
    for (path, sync) in followers {
        if let Some(value) = values.get(path.as_str())
            && let Err(error) = sync(value)
        {
            refused.get_or_insert(error);
        }
    }
    refused.map_or(Ok(()), |error| Err(error.into()))
}

/// Controls following fields. Dropped controls are swept whenever the list has
/// doubled since the last sweep, so registering stays linear overall.
#[derive(Default)]
pub(super) struct Followers {
    pub(super) list: Vec<Follower>,
    pub(super) swept: usize,
}

impl Followers {
    pub(super) fn push(&mut self, follower: Follower) {
        if self.list.len() >= 2 * self.swept.max(64) {
            self.list
                .retain(|follower| follower.sync.strong_count() > 0);
            self.swept = self.list.len();
        }
        self.list.push(follower);
    }
}
