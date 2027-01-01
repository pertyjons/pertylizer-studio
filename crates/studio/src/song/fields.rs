//! Reads and writes parameter fields by path.
use super::*;

#[derive(Clone, Copy)]
enum FieldScope {
    Dsp,
    Module,
}

impl Song {
    /// Whether the document's type for a field takes a native token.
    pub fn accepts_field(&self, node: NodeId, path: &str, token: &str) -> bool {
        let snapshot = self.core.snapshot();
        let Some((_, _, owner)) =
            parameter_fields::nodes(snapshot.document()).find(|(_, id, _)| *id == node)
        else {
            return false;
        };
        match owner {
            ParameterOwner::Native(definition) => parameter_fields::FieldChange::new(path, token)
                .and_then(|change| change.apply(&mut definition.clone()))
                .is_ok(),
            ParameterOwner::Script { .. } => owner.operation(node, path, token).is_ok(),
        }
    }

    /// Registers a control to follow a field for as long as it lives.
    pub fn watch_field(&self, node: NodeId, path: &str, sync: &FieldSync) {
        self.followers.borrow_mut().push(Follower {
            node,
            path: path.to_owned(),
            sync: Rc::downgrade(sync),
        });
    }

    pub(super) fn followers(&self, node: NodeId, path: Option<&str>) -> Vec<(String, FieldSync)> {
        self.followers
            .borrow()
            .list
            .iter()
            .filter(|f| f.node == node && path.is_none_or(|path| path == f.path))
            .filter_map(|f| Some((f.path.clone(), f.sync.upgrade()?)))
            .collect()
    }

    pub fn parameter_nodes(&self) -> Result<Vec<(GraphId, NodeId, String)>, Error> {
        let snapshot = self.core.snapshot();
        parameter_fields::nodes(snapshot.document())
            .map(|(graph, node, owner)| Ok((graph, node, owner.variant()?)))
            .collect()
    }

    pub fn parameters(&self, node: NodeId) -> Result<Value, Error> {
        let snapshot = self.core.snapshot();
        let (_, _, owner) = parameter_fields::nodes(snapshot.document())
            .find(|(_, id, _)| *id == node)
            .ok_or("Unknown project node")?;
        Ok(Value::Array(owner.descriptors()?))
    }

    pub fn read_field(&self, node: NodeId, path: &str) -> Result<Value, Error> {
        let snapshot = self.core.snapshot();
        let (_, _, owner) = parameter_fields::nodes(snapshot.document())
            .find(|(_, id, _)| *id == node)
            .ok_or("Unknown project node")?;
        owner
            .descriptor(path)?
            .ok_or_else(|| "Unknown parameter path".into())
    }

    /// Writes several fields of one node as one revision, or none of them.
    pub fn write_fields_json(
        &mut self,
        expected: ExpectedRevision,
        node: NodeId,
        fields: &[(String, String)],
    ) -> Result<(), Error> {
        self.publish_fields(expected, node, fields, FieldScope::Module)
    }

    fn publish_fields(
        &mut self,
        expected: ExpectedRevision,
        node: NodeId,
        fields: &[(String, String)],
        scope: FieldScope,
    ) -> Result<(), Error> {
        let snapshot = self.core.snapshot();
        if expected != snapshot.revision().expected() {
            return Err("Stale or foreign document revision".into());
        }
        use parameter_fields::{FieldChange, grid::GridSource};
        let source = match scope {
            FieldScope::Dsp => None,
            FieldScope::Module => GridSource::find(snapshot.document().data(), node),
        };
        let owner = parameter_fields::nodes(snapshot.document()).find(|(_, id, _)| *id == node);
        let operations = fields
            .iter()
            .map(|(path, encoded)| {
                if source.is_some_and(|s| s.owns(path)) {
                    Ok(ProjectOperation::SetGridField {
                        node,
                        change: FieldChange::new(path, encoded)?,
                    })
                } else {
                    owner
                        .ok_or(parameter_fields::FieldError::Unknown)?
                        .2
                        .operation(node, path, encoded)
                }
            })
            .collect::<Result<Vec<_>, parameter_fields::FieldError>>()?;
        self.apply_all(perty_project::authoring::operations::AtomicEdit::new(
            operations,
        ))
    }

    pub fn write_field_json(
        &mut self,
        expected: ExpectedRevision,
        node: NodeId,
        path: &str,
        encoded: &str,
    ) -> Result<(), Error> {
        // Keep DSP-only discovery for MCP callers.
        self.publish_fields(
            expected,
            node,
            &[(path.to_owned(), encoded.to_owned())],
            FieldScope::Dsp,
        )
    }

    pub fn binding(
        &self,
        base: pert_ui::ParameterId,
    ) -> Result<pert_ui::ParameterId, pert_ui::RuntimeError> {
        let mut bindings = self.bindings.borrow_mut();
        let binding = match bindings.get(&base) {
            Some(previous) => previous.next_incarnation()?,
            None => base.clone(),
        };
        bindings.insert(base, binding.clone());
        Ok(binding)
    }
}
