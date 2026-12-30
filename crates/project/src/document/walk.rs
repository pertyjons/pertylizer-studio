//! Collect declarations and references across the whole document.
use super::*;

pub(crate) struct DocumentWalk {
    declarations: Vec<EntityDeclaration>,
    references: Vec<Reference>,
    dsp_nodes: BTreeSet<EntityIdentity>,
    mod_grid_modules: BTreeSet<EntityIdentity>,
    note_graphs: BTreeSet<EntityIdentity>,
    /// The top-level part whose references follow.
    user: Option<EntityIdentity>,
    /// The module of a graph whose references follow.
    module: Option<EntityIdentity>,
}
enum ReferenceRole {
    Any,
    DspNode,
    ModGridModule,
    EditorGraphs(Vec<GraphId>),
    NoteGraph,
}
struct Reference {
    user: Option<EntityIdentity>,
    module: Option<EntityIdentity>,
    target: EntityIdentity,
    owner: Option<EntityOwner>,
    role: ReferenceRole,
    field: &'static str,
}
impl DocumentWalk {
    pub(crate) fn new() -> Self {
        Self {
            declarations: vec![],
            references: vec![],
            dsp_nodes: BTreeSet::new(),
            mod_grid_modules: BTreeSet::new(),
            note_graphs: BTreeSet::new(),
            user: None,
            module: None,
        }
    }
    /// Notes that what `visit` refers to comes from one module.
    pub(crate) fn within(
        &mut self,
        module: crate::identity::NodeId,
        visit: impl FnOnce(&mut Self),
    ) {
        let outer = self.module.replace(EntityIdentity::of(module));
        visit(self);
        self.module = outer;
    }
    pub(crate) fn root<I: PersistentId>(&mut self, id: I) {
        self.user = Some(EntityIdentity::of(id));
        self.declarations.push(EntityDeclaration::root(id));
    }
    pub(crate) fn referenced_entities(&self) -> impl Iterator<Item = EntityIdentity> + '_ {
        self.references.iter().map(|reference| reference.target)
    }
    pub(crate) fn owned<I: PersistentId, O: PersistentId>(&mut self, id: I, owner: O) {
        self.declarations.push(EntityDeclaration::owned(id, owner));
    }
    pub(crate) fn reference<I: PersistentId>(&mut self, id: I, field: &'static str) {
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(id),
            owner: None,
            role: ReferenceRole::Any,
            field,
        });
    }
    pub(crate) fn owned_reference<I: PersistentId>(
        &mut self,
        id: I,
        owner: EntityOwner,
        field: &'static str,
    ) {
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(id),
            owner: Some(owner),
            role: ReferenceRole::Any,
            field,
        });
    }
    pub(crate) fn editor_node_reference(
        &mut self,
        node: crate::identity::NodeId,
        graphs: Vec<GraphId>,
        field: &'static str,
    ) {
        if let [graph] = graphs.as_slice() {
            self.owned_reference(node, EntityOwner::Entity(EntityIdentity::of(*graph)), field);
            return;
        }
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(node),
            owner: None,
            role: ReferenceRole::EditorGraphs(graphs),
            field,
        });
    }
    pub(crate) fn register_note_graph(&mut self, graph: crate::identity::GraphId) {
        self.note_graphs.insert(EntityIdentity::of(graph));
    }
    pub(crate) fn note_graph_reference(
        &mut self,
        graph: crate::identity::GraphId,
        field: &'static str,
    ) {
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(graph),
            owner: Some(EntityOwner::Document),
            role: ReferenceRole::NoteGraph,
            field,
        });
    }
    pub(crate) fn register_dsp_node(&mut self, node: crate::identity::NodeId) {
        self.dsp_nodes.insert(EntityIdentity::of(node));
    }
    pub(crate) fn register_mod_grid_module(&mut self, node: crate::identity::NodeId) {
        self.mod_grid_modules.insert(EntityIdentity::of(node));
    }
    pub(crate) fn mod_grid_module_reference(
        &mut self,
        node: crate::identity::NodeId,
        field: &'static str,
    ) {
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(node),
            owner: None,
            role: ReferenceRole::ModGridModule,
            field,
        });
    }
    pub(crate) fn dsp_node_reference(
        &mut self,
        node: crate::identity::NodeId,
        field: &'static str,
    ) {
        self.references.push(Reference {
            user: self.user,
            module: self.module,
            target: EntityIdentity::of(node),
            owner: None,
            role: ReferenceRole::DspNode,
            field,
        });
    }
    pub(crate) fn validate(
        self,
        allocation: &AllocationState,
    ) -> Result<IdentityTable, DocumentError> {
        let table = IdentityTable::validate(allocation, self.declarations)?;
        for reference in self.references {
            table
                .require_erased(reference.target, reference.owner)
                .map_err(|error| DocumentError::Reference {
                    field: reference.field,
                    error,
                })?;
            if let ReferenceRole::EditorGraphs(graphs) = &reference.role {
                let owner = table.owner_of(reference.target)?;
                if !graphs
                    .iter()
                    .any(|graph| owner == EntityOwner::Entity(EntityIdentity::of(*graph)))
                {
                    return Err(DocumentError::EditorNodeScope {
                        node: reference.target,
                        graphs: graphs.clone(),
                    });
                }
            }
            if matches!(reference.role, ReferenceRole::NoteGraph)
                && !self.note_graphs.contains(&reference.target)
            {
                return Err(DocumentError::GraphRole {
                    field: reference.field,
                    target: reference.target,
                });
            }
            if matches!(reference.role, ReferenceRole::DspNode)
                && !self.dsp_nodes.contains(&reference.target)
            {
                return Err(DocumentError::NodeRole {
                    field: reference.field,
                    target: reference.target,
                });
            }
            if matches!(reference.role, ReferenceRole::ModGridModule)
                && !self.mod_grid_modules.contains(&reference.target)
            {
                return Err(DocumentError::NodeRole {
                    field: reference.field,
                    target: reference.target,
                });
            }
        }
        Ok(table)
    }
}

/// A reference to a part of the project from another top-level part, such as a track,
/// a clip, an instrument, a sample map or a Mod Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Use {
    pub by: EntityIdentity,
    /// The same name that a missing reference is reported with.
    pub field: &'static str,
}

impl ProjectCandidate {
    /// What refers to `id` or to anything inside it, in document order. What the part
    /// refers to within itself does not count, and neither do saved editor layouts.
    pub fn uses(&self, id: impl PersistentId) -> Result<Vec<Use>, DocumentError> {
        let walk = self.walk()?;
        let mut inside = BTreeSet::from([EntityIdentity::of(id)]);
        // An owner is declared before what it owns.
        for declaration in &walk.declarations {
            if matches!(declaration.owner(), EntityOwner::Entity(owner) if inside.contains(&owner))
            {
                inside.insert(declaration.identity());
            }
        }
        let uses = walk.references.iter().filter_map(|reference| {
            let by = reference.user.filter(|by| !inside.contains(by))?;
            if reference.module.is_some_and(|from| inside.contains(&from)) {
                return None;
            }
            inside.contains(&reference.target).then_some(Use {
                by,
                field: reference.field,
            })
        });
        Ok(uses.collect())
    }

    pub(super) fn walk(&self) -> Result<DocumentWalk, DocumentError> {
        let mut walk = DocumentWalk::new();
        walk.reference(self.default_tuning, "project.default_tuning");
        for tuning in &self.tunings {
            walk.declarations.extend(tuning.identity_declarations());
        }
        walk.declarations
            .extend(self.sampling.identity_declarations());
        for map in self.sampling.maps() {
            walk.user = Some(EntityIdentity::of(map.id()));
            for zone in map.zones() {
                walk.reference(zone.sample(), "sample_zone.sample");
            }
        }
        for instrument in &self.instruments {
            instrument.walk(&mut walk);
        }
        for track in &self.tracks {
            walk.root(track.id());
            let lanes = match track {
                Track::Instrument(track) => {
                    if let Some(id) = track.instrument {
                        walk.reference(id, "track.instrument");
                    }
                    for send in &track.sends {
                        walk.reference(send.target, "track.send");
                    }
                    &track.automation
                }
                Track::Automation(track) => {
                    if let Some(target) = &track.target {
                        target.walk(&mut walk);
                    }
                    &track.automation
                }
            };
            for lane in lanes {
                walk.owned(lane.id, track.id());
                if let TrackLaneTarget::Absolute(target) = &lane.target {
                    target.owner.walk(&mut walk);
                }
            }
        }
        walk.root(self.master.id);
        self.master.effects.walk(self.master.id, &mut walk);
        walk_order(&self.master.effects, &self.master.effect_order, &mut walk);
        for bus in &self.returns {
            walk.root(bus.id);
            bus.effects.walk(bus.id, &mut walk);
            walk_order(&bus.effects, &bus.effect_order, &mut walk);
            for send in &bus.sends {
                walk.reference(send.target, "bus.send");
            }
        }
        for lane in &self.automation {
            walk.root(lane.id);
            lane.target.owner.walk(&mut walk);
        }
        for graph in &self.note_graphs {
            graph.walk(&mut walk);
        }
        for graph in &self.mod_grids {
            graph.walk(&mut walk);
        }
        for pattern in &self.patterns {
            pattern.walk(&mut walk);
        }
        for clip in &self.automation_clips {
            clip.walk(&mut walk);
        }
        for placement in &self.placements {
            placement.walk(&mut walk);
        }
        self.transport.walk(&mut walk);
        let editor = walk.references.len();
        self.editor.walk(&mut walk, &self.instruments)?;
        for reference in walk.references.iter_mut().skip(editor) {
            reference.user = None;
        }
        Ok(walk)
    }
}

fn walk_order(graph: &GraphDefinition, order: &[crate::identity::NodeId], walk: &mut DocumentWalk) {
    for id in order {
        walk.owned_reference(
            *id,
            EntityOwner::Entity(EntityIdentity::of(graph.id)),
            "effect.order",
        );
    }
}
pub(crate) fn validate_order(
    graph: &GraphDefinition,
    order: &[crate::identity::NodeId],
) -> Result<(), DocumentError> {
    let unique: BTreeSet<_> = order.iter().copied().collect();
    let nodes: BTreeSet<_> = graph.nodes.iter().map(|node| node.id).collect();
    if let Some(&node) = nodes.difference(&unique).next() {
        return Err(DocumentError::MissingOrderedEffect {
            graph: graph.id,
            node,
        });
    }
    if unique.len() != order.len() || unique != nodes {
        return Err(DocumentError::InsertOrder);
    }
    Ok(())
}
