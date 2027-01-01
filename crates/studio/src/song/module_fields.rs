//! Studio bindings include grid fields without expanding DSP discovery on the wire.
use super::*;
use perty_project::authoring::parameter_fields::{FieldChange, grid::GridSource};

impl Song {
    pub(crate) fn module_values(
        &self,
        node: NodeId,
    ) -> Result<std::collections::HashMap<String, Value>, Error> {
        let snapshot = self.core.snapshot();
        let source = GridSource::find(snapshot.document().data(), node);
        let mut values = std::collections::HashMap::new();
        if let Some(grid) = source {
            let body = grid.values()?;
            for field in grid.info()?.groups.iter().flat_map(|group| group.fields) {
                values.insert(
                    format!("/{}", field.key),
                    body.get(field.key).ok_or("Missing grid field")?.clone(),
                );
            }
            if !matches!(
                grid,
                GridSource::Mod(perty_project::mod_grid::ModGridConfig::Module { .. })
            ) {
                return Ok(values);
            }
        }
        let discovered = match self.parameters(node) {
            Ok(fields) => fields,
            Err(error)
                if !values.is_empty()
                    && matches!(
                        error.downcast_ref::<parameter_fields::FieldError>(),
                        Some(parameter_fields::FieldError::Script(_))
                    ) =>
            {
                return Ok(values);
            }
            Err(error) => return Err(error),
        };
        let Value::Array(fields) = discovered else {
            return Err("Invalid parameter discovery result".into());
        };
        for mut field in fields {
            let path = field["path"]
                .as_str()
                .ok_or("Missing field path")?
                .to_owned();
            values.insert(path, field["native_value"].take());
        }
        Ok(values)
    }

    pub(crate) fn accepts_module_field(&self, node: NodeId, path: &str, token: &str) -> bool {
        let snapshot = self.core.snapshot();
        if GridSource::find(snapshot.document().data(), node).is_some_and(|s| s.owns(path)) {
            return FieldChange::new(path, token)
                .is_ok_and(|change| GridSource::accepts(&snapshot, node, &change));
        }
        self.accepts_field(node, path, token)
    }

    pub(crate) fn write_module_field(
        &mut self,
        expected: ExpectedRevision,
        node: NodeId,
        path: &str,
        encoded: &str,
    ) -> Result<(), Error> {
        self.write_fields_json(expected, node, &[(path.to_owned(), encoded.to_owned())])
    }

    pub(crate) fn patch_preview(
        &self,
        node: NodeId,
        path: &str,
    ) -> Option<(
        DialPreview,
        perty_render::owned_patch::jobs::LiveParameterTarget,
    )> {
        use perty_render::owned_patch::jobs::{LiveParameterTarget, live_parameters};
        let preview = self.dial_preview.as_ref()?;
        let snapshot = self.core.snapshot();
        let node = snapshot
            .document()
            .data()
            .dsp_nodes()
            .find(|n| n.id == node)?;
        live_parameters::is_live_candidate(&node.definition, path).then(|| {
            (
                preview.clone(),
                LiveParameterTarget::node_field(node.id, path),
            )
        })
    }
}
