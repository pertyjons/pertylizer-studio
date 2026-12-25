//! Remap template-owned script identities. Only Script parameter addresses
//! can refer to a template child. Signal and native addresses always name roots.
use super::*;
use crate::{
    identity::ScriptStateId,
    mod_matrix::{ControlScriptNode, ModMatrixDefinition, ModulationSource},
    script_bindings::{ScriptBindingTable, ScriptBindingTarget, ScriptParameterAddress},
};
use std::collections::BTreeMap;

pub(in crate::authoring::operations::grids) fn allocate_owned(
    config: &mut ModGridConfig,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    created: &mut Vec<EntityIdentity>,
) -> Result<(), EditError> {
    let ModGridConfig::Module { definition, .. } = config else {
        return Ok(());
    };
    match definition.as_mut() {
        NodeDefinition::Script(script) => {
            let state = batch.allocate()?;
            *script = script.with_copied_state(state, Ok::<_, EditError>)?;
            created.push(EntityIdentity::of(state));
        }
        NodeDefinition::ModMatrix(matrix) => **matrix = instantiate(matrix, base, batch, created)?,
        _ => {}
    }
    Ok(())
}

fn instantiate(
    matrix: &ModMatrixDefinition,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    created: &mut Vec<EntityIdentity>,
) -> Result<ModMatrixDefinition, EditError> {
    let known = existing(base)?;
    let external = |node: NodeId| {
        let id = EntityIdentity::of(node);
        if known.contains(&id) {
            Ok(())
        } else {
            Err(EditError::Missing(id))
        }
    };
    let mut children = BTreeMap::new();
    matrix.for_each_script(&mut |id, _| {
        let child: NodeId = batch.allocate()?;
        let state: ScriptStateId = batch.allocate()?;
        if children.insert(id, (child, state)).is_some() {
            return Err(EditError::Invalid("Duplicate matrix child identity"));
        }
        created.extend([EntityIdentity::of(child), EntityIdentity::of(state)]);
        Ok(())
    })?;
    let mut slots = matrix.slots().to_vec();
    for slot in &mut slots {
        match &slot.source {
            Some(ModulationSource::Signal { node, .. }) => external(*node)?,
            Some(ModulationSource::Parameter { address, .. }) => external(address.node)?,
            Some(ModulationSource::Macro(_)) | None => {}
        }
        if let Some(target) = &slot.destination {
            external(target.node)?
        }
        let Some(child) = &mut slot.script else {
            continue;
        };
        let &(id, state) = children
            .get(&child.id())
            .ok_or(EditError::Invalid("Unknown matrix child"))?;
        let mut rows = child.definition().bindings().rows().to_vec();
        for row in &mut rows {
            if let ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script { node, .. },
                ..
            } = &mut row.target
                && let Some(&(fresh, _)) = children.get(node)
            {
                if crate::authoring::parameter_fields::script_owner(base.data(), *node).is_some() {
                    return Err(EditError::Invalid(
                        "Ambiguous Script parameter target in matrix template",
                    ));
                }
                *node = fresh;
            } else if let Some(target) = row.target.node() {
                external(target)?;
            }
        }
        let bindings = ScriptBindingTable::new(rows)
            .map_err(|_| EditError::Invalid("Invalid matrix bindings"))?;
        let definition = child
            .definition()
            .with_bindings(bindings)
            .with_copied_state(state, Ok::<_, EditError>)?;
        *child = ControlScriptNode::new(id, child.description().to_owned(), definition)
            .map_err(|_| EditError::Invalid("Invalid matrix child"))?;
    }
    ModMatrixDefinition::new(matrix.grid_size(), slots)
        .map_err(|_| EditError::Invalid("Invalid matrix template"))
}
