//! Grid fields share the native edit path and keep their own typed validation.
use super::{
    FieldChange, FieldError, NodeId, ParameterOwner, ProjectCandidate, Value, encoded_node,
};
use crate::{
    authoring::presentation::{self, ModulePresentation},
    graph::NodeDefinition,
    mod_grid::ModGridConfig,
    note_grid::NoteGridConfig,
};

#[derive(Clone, Copy, PartialEq)]
pub enum GridSource<'a> {
    Note(&'a NoteGridConfig),
    Mod(&'a ModGridConfig),
}

impl<'a> GridSource<'a> {
    pub fn find(data: &'a ProjectCandidate, id: NodeId) -> Option<Self> {
        data.note_graphs
            .iter()
            .flat_map(|g| &g.nodes)
            .find(|n| n.id == id)
            .map(|n| Self::Note(&n.config))
            .or_else(|| {
                data.mod_grids
                    .iter()
                    .flat_map(|g| &g.data().nodes)
                    .find(|n| n.id == id)
                    .map(|n| Self::Mod(&n.config))
            })
    }

    pub fn info(self) -> Result<&'static ModulePresentation, FieldError> {
        match self {
            Self::Note(c) => presentation::note_grid::module(c),
            Self::Mod(c) => presentation::mod_grid::module(c),
        }
        .ok_or(FieldError::Unknown)
    }

    /// The name on the module's card. A hosted module keeps its own name.
    pub fn short_name(self) -> Result<&'static str, FieldError> {
        if let Self::Mod(ModGridConfig::Module { definition, .. }) = self {
            let variant = match definition.as_ref() {
                NodeDefinition::Script(_) => "script".to_owned(),
                native => ParameterOwner::Native(native).variant()?,
            };
            return Ok(presentation::module(&variant).map_or("Module", |info| info.short_name));
        }
        Ok(self.info()?.short_name)
    }

    pub fn owns(self, path: &str) -> bool {
        self.info().is_ok_and(|info| {
            info.field(path)
                .is_some_and(|p| path.strip_prefix('/') == Some(p.text.key))
        })
    }

    pub fn values(self) -> Result<Value, FieldError> {
        let (_, body) = match self {
            Self::Note(c) => encoded_node(c)?,
            Self::Mod(ModGridConfig::Module { seed, .. }) => {
                return Ok(serde_json::json!({"grid_seed":seed}));
            }
            Self::Mod(c) => encoded_node(c)?,
        };
        Ok(serde_json::from_str(body.get())?)
    }

    /// Palette defaults. A project reference keeps its current identity.
    pub fn reset_values(self) -> Result<Value, FieldError> {
        let preset = match self {
            Self::Note(config) => {
                let preset = presentation::note_grid::creation_presets()?
                    .into_iter()
                    .find(|p| std::mem::discriminant(p) == std::mem::discriminant(config))
                    .ok_or(FieldError::Unknown)?;
                return GridSource::Note(&preset).values();
            }
            Self::Mod(config) => presentation::mod_grid::reset(config)?,
        };
        GridSource::Mod(&preset).values()
    }

    /// Use the same candidate checks for control admission and publication.
    pub fn accepts(
        snapshot: &crate::authoring::revision::ProjectSnapshot,
        id: NodeId,
        change: &FieldChange,
    ) -> bool {
        let data = snapshot.document().data();
        // Reference fields also need the root census, owner roles and selectors.
        if matches!(
            GridSource::find(data, id),
            Some(GridSource::Mod(
                ModGridConfig::Target { .. } | ModGridConfig::AudioTap { .. }
            ))
        ) && matches!(change.path.as_str(), "/source" | "/target")
        {
            let mut candidate = snapshot.document().candidate();
            return apply(&mut candidate, id, change).is_ok()
                && candidate.validate(snapshot.assets()).is_ok();
        }
        if let Some(grid) = data
            .note_graphs
            .iter()
            .find(|g| g.nodes.iter().any(|n| n.id == id))
        {
            return edit_note(&mut grid.clone(), id, change).is_ok();
        }
        data.mod_grids
            .iter()
            .find(|g| g.data().nodes.iter().any(|n| n.id == id))
            .is_some_and(|grid| edit_mod(grid, id, change).is_ok())
    }

    fn changed<T: serde::Serialize + serde::de::DeserializeOwned>(
        self,
        config: &T,
        change: &FieldChange,
    ) -> Result<T, FieldError> {
        if !self.owns(&change.path) {
            return Err(FieldError::Unknown);
        }
        let key = match self {
            Self::Mod(ModGridConfig::Module { .. }) => "seed",
            _ => change.path.trim_start_matches('/'),
        };
        let (variant, body) = encoded_node(config)?;
        change.decode(variant, &body, &[key])
    }
}

pub(in crate::authoring) fn apply(
    data: &mut ProjectCandidate,
    id: NodeId,
    change: &FieldChange,
) -> Result<(), FieldError> {
    if let Some(grid) = data
        .note_graphs
        .iter_mut()
        .find(|g| g.nodes.iter().any(|n| n.id == id))
    {
        return edit_note(grid, id, change);
    }
    let grid = data
        .mod_grids
        .iter_mut()
        .find(|g| g.data().nodes.iter().any(|n| n.id == id))
        .ok_or(FieldError::Unknown)?;
    *grid = edit_mod(grid, id, change)?;
    Ok(())
}

fn edit_note(
    grid: &mut crate::note_grid::NoteGrid,
    id: NodeId,
    change: &FieldChange,
) -> Result<(), FieldError> {
    let node = grid
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or(FieldError::Unknown)?;
    let next = GridSource::Note(&node.config).changed(&node.config, change)?;
    let dependencies_changed = node.config.external_reads() != next.external_reads();
    node.config = next;
    grid.validate_structure()
        .map_err(|_| FieldError::NoteGrid)?;
    if dependencies_changed {
        crate::note_grid::check_topology(grid).map_err(|_| FieldError::NoteGrid)?;
    }
    Ok(())
}

fn edit_mod(
    grid: &crate::mod_grid::ModGridDefinition,
    id: NodeId,
    change: &FieldChange,
) -> Result<crate::mod_grid::ModGridDefinition, FieldError> {
    let mut next = grid.candidate();
    let node = next
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or(FieldError::Unknown)?;
    node.config = GridSource::Mod(&node.config).changed(&node.config, change)?;
    Ok(next.try_into()?)
}
