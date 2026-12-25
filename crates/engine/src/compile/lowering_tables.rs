//! Bounded flat metadata/traversal arrays; schedule and nested backing remain separate.
//! The borrowed scalar lookup backing overlaps state construction and is charged by
//! LoweringLookup, rather than included in this component's requested backing.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use super::*;
const STORAGE: StorageContext = StorageContext::new(PreparationStage::LoweringTables);
type StateRow = (NodeId, crate::ir::ExecutionScope, NodeSlot);

/// Physical binding record bounds; target rows and addresses have different multiplicities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct BindingTableShape {
    parameters: PreparationEntries,
    parameter_addresses: PreparationEntries,
    taps: PreparationEntries,
    tap_addresses: PreparationEntries,
    notes: PreparationEntries,
}
impl BindingTableShape {
    /// Notes bound both target and address arrays once per authored playable node.
    pub const fn new(
        parameters: PreparationEntries,
        parameter_addresses: PreparationEntries,
        taps: PreparationEntries,
        tap_addresses: PreparationEntries,
        notes: PreparationEntries,
    ) -> Self {
        Self {
            parameters,
            parameter_addresses,
            taps,
            tap_addresses,
            notes,
        }
    }
}
/// Bounds for the twelve flat arrays, distinct from stable IDs and execution slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringTableShape {
    bindings: BindingTableShape,
    instance_groups: PreparationEntries,
    instance_group_owners: PreparationEntries,
    sum_groups: PreparationEntries,
    sum_group_owners: PreparationEntries,
    voice_identities: PreparationEntries,
    authored: PreparationEntries,
    non_voice: PreparationEntries,
    order: PreparationEntries,
}
impl LoweringTableShape {
    /// Describe binding, instance/sum group, state and traversal record bounds.
    pub const fn new(
        bindings: BindingTableShape,
        instance_groups: PreparationEntries,
        sum_groups: PreparationEntries,
        authored: PreparationEntries,
        non_voice: PreparationEntries,
        order: PreparationEntries,
    ) -> Self {
        Self {
            bindings,
            instance_groups,
            instance_group_owners: PreparationEntries::new(0),
            sum_groups,
            sum_group_owners: PreparationEntries::new(0),
            voice_identities: PreparationEntries::new(0),
            authored,
            non_voice,
            order,
        }
    }

    /// Include local voice-group ownership and logical-to-local identity tables.
    pub const fn with_local_voice_groups(
        mut self,
        instance_group_owners: PreparationEntries,
        sum_group_owners: PreparationEntries,
        voice_identities: PreparationEntries,
    ) -> Self {
        self.instance_group_owners = instance_group_owners;
        self.sum_group_owners = sum_group_owners;
        self.voice_identities = voice_identities;
        self
    }

    /// Count immutable metadata with checked arithmetic, without allocation or DSP.
    /// Compensation counts edge entries rather than expanded runtime instances.
    pub fn for_graph(
        ir: &GraphIr,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        let (mut p, mut pa, mut t, mut ta, mut n, mut a, mut nv, mut voice_nodes) = (
            0_usize, 0_usize, 0_usize, 0_usize, 0_usize, 0_usize, 0_usize, 0_usize,
        );
        for node in ir.nodes() {
            let Some(descriptor) = ir.descriptor(node.kind()) else {
                continue;
            };
            let voice = node.scope().is_voice();
            let instances = usize::try_from(ir.scope_voice_instances(node.scope()).get())
                .map_err(|_| layout())?;
            let controls = descriptor
                .controls
                .iter()
                .filter(|spec| spec.law.admits_writes())
                .count();
            let taps = crate::node::declaration(node.kind()).map_or(0, |decl| decl.taps.len());
            p = add(p, mul(controls, instances)?)?;
            pa = add(pa, controls)?;
            t = add(t, mul(taps, instances)?)?;
            ta = add(ta, taps)?;
            n = add(n, usize::from(descriptor.note_control.is_some()))?;
            a = add(a, 1)?;
            if voice {
                voice_nodes = add(voice_nodes, 1)?;
            } else {
                nv = add(nv, 1)?;
            }
        }
        let sums = ir.voice_sum_port_count();
        let compensated = paths
            .edges()
            .iter()
            .filter(|e| e.compensation() != FrameCount::ZERO)
            .count();
        let instance_groups = PreparationEntries::new(add(add(voice_nodes, compensated)?, sums)?);
        let sum_groups = PreparationEntries::new(sums);
        let shape = Self::new(
            BindingTableShape::new(
                PreparationEntries::new(p),
                PreparationEntries::new(pa),
                PreparationEntries::new(t),
                PreparationEntries::new(ta),
                PreparationEntries::new(n),
            ),
            instance_groups,
            sum_groups,
            PreparationEntries::new(a),
            PreparationEntries::new(nv),
            PreparationEntries::new(ir.nodes().len()),
        );
        if ir.has_local_voice_groups() {
            let identities = usize::try_from(ir.identity_indices()).map_err(|_| layout())?;
            Ok(shape.with_local_voice_groups(
                instance_groups,
                sum_groups,
                PreparationEntries::new(identities),
            ))
        } else {
            Ok(shape)
        }
    }
}
const fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::LoweringTables,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}
/// Conservative requested array backing; stack headers/allocator overhead/RSS are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringTableStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl LoweringTableStorageQuote {
    /// Check ten retained layouts and two scratch layouts without allocating.
    pub fn for_shape(s: LoweringTableShape) -> Result<Self, PreparationStorageError> {
        let b = s.bindings;
        let mut retained = PreparedBytes::NONE;
        for bytes in [
            STORAGE.bytes::<ParameterTarget>(b.parameters.get())?,
            STORAGE.bytes::<ParameterAddress>(b.parameter_addresses.get())?,
            STORAGE.bytes::<crate::plan::TapTarget>(b.taps.get())?,
            STORAGE.bytes::<crate::plan::TapAddress>(b.tap_addresses.get())?,
            STORAGE.bytes::<NoteTarget>(b.notes.get())?,
            STORAGE.bytes::<NoteAddress>(b.notes.get())?,
            STORAGE.bytes::<NodeSlot>(s.instance_groups.get())?,
            STORAGE.bytes::<crate::plan::VoiceGroupIndex>(s.instance_group_owners.get())?,
            STORAGE.bytes::<NodeSlot>(s.sum_groups.get())?,
            STORAGE.bytes::<crate::plan::VoiceGroupIndex>(s.sum_group_owners.get())?,
            STORAGE.bytes::<crate::plan::VoiceIdentityEntry>(s.voice_identities.get())?,
            STORAGE.bytes::<StateRow>(s.authored.get())?,
            STORAGE.bytes::<StateRow>(s.non_voice.get())?,
        ] {
            retained = STORAGE.add(retained, bytes)?;
        }
        let scratch = STORAGE.add(
            STORAGE.bytes::<NodeId>(s.order.get())?,
            STORAGE.bytes::<usize>(b.taps.get())?,
        )?;
        Ok(Self {
            construction: STORAGE.add(retained, scratch)?,
            retained,
        })
    }
    /// Read metadata bounds, including the already analysed compensation edge set.
    pub fn for_graph(
        ir: &GraphIr,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(LoweringTableShape::for_graph(ir, paths)?)
    }
    /// Bound all twelve arrays together; their maxima need not coexist.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Bound the ten Vec capacities moved into the plan, including unused records.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
#[derive(Clone, Copy)]
pub(super) enum Role {
    Parameters,
    ParameterAddresses,
    Taps,
    TapAddresses,
    Notes,
    NoteAddresses,
    InstanceGroups,
    InstanceGroupOwners,
    SumGroups,
    SumGroupOwners,
    Order,
    TapReads,
    Authored,
    NonVoice,
}
impl Role {
    const fn name(self) -> &'static str {
        match self {
            Self::Parameters => "lowering parameter rows",
            Self::ParameterAddresses => "lowering parameter addresses",
            Self::Taps => "lowering tap rows",
            Self::TapAddresses => "lowering tap addresses",
            Self::Notes => "lowering note rows",
            Self::NoteAddresses => "lowering note addresses",
            Self::InstanceGroups => "lowering instance groups",
            Self::InstanceGroupOwners => "lowering instance group owners",
            Self::SumGroups => "lowering sum groups",
            Self::SumGroupOwners => "lowering sum group owners",
            Self::Order => "lowering walk order",
            Self::TapReads => "lowering tapped indices",
            Self::Authored => "lowering authored state rows",
            Self::NonVoice => "lowering nonvoice state rows",
        }
    }
}
fn reserve<T>(n: usize, role: Role) -> Result<Vec<T>, PreparationStorageError> {
    STORAGE.reserve(n, role.name())
}
pub(super) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    role: Role,
) -> Result<(), PreparationStorageError> {
    STORAGE.push(out, value, role.name())
}
pub(super) struct Initial {
    pub(super) parameter_targets: Vec<ParameterTarget>,
    pub(super) parameter_addresses: Vec<ParameterAddress>,
    pub(super) taps: Vec<crate::plan::TapTarget>,
    pub(super) tap_addresses: Vec<crate::plan::TapAddress>,
    pub(super) note_targets: Vec<NoteTarget>,
    pub(super) note_addresses: Vec<NoteAddress>,
    pub(super) instance_groups: Vec<NodeSlot>,
    pub(super) instance_group_owners: Vec<crate::plan::VoiceGroupIndex>,
    pub(super) sum_groups: Vec<NodeSlot>,
    pub(super) sum_group_owners: Vec<crate::plan::VoiceGroupIndex>,
}
impl Initial {
    pub(super) fn new(
        ir: &GraphIr,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(LoweringTableShape::for_graph(ir, paths)?)
    }
    fn for_shape(s: LoweringTableShape) -> Result<Self, PreparationStorageError> {
        let _quote = LoweringTableStorageQuote::for_shape(s)?;
        let b = s.bindings;
        Ok(Self {
            parameter_targets: reserve(b.parameters.get(), Role::Parameters)?,
            parameter_addresses: reserve(b.parameter_addresses.get(), Role::ParameterAddresses)?,
            taps: reserve(b.taps.get(), Role::Taps)?,
            tap_addresses: reserve(b.tap_addresses.get(), Role::TapAddresses)?,
            note_targets: reserve(b.notes.get(), Role::Notes)?,
            note_addresses: reserve(b.notes.get(), Role::NoteAddresses)?,
            instance_groups: reserve(s.instance_groups.get(), Role::InstanceGroups)?,
            instance_group_owners: reserve(
                s.instance_group_owners.get(),
                Role::InstanceGroupOwners,
            )?,
            sum_groups: reserve(s.sum_groups.get(), Role::SumGroups)?,
            sum_group_owners: reserve(s.sum_group_owners.get(), Role::SumGroupOwners)?,
        })
    }
}
pub(super) fn walk_order(
    ir: &GraphIr,
    validated: &Validated,
) -> Result<(Vec<NodeId>, usize), PreparationStorageError> {
    let mut order = reserve(validated.order().len(), Role::Order)?;
    for id in validated
        .order()
        .iter()
        .copied()
        .filter(|id| ir.is_modulation_source(*id))
    {
        push(&mut order, id, Role::Order)?;
    }
    let sources = order.len();
    for id in validated
        .order()
        .iter()
        .copied()
        .filter(|id| !ir.is_modulation_source(*id))
    {
        push(&mut order, id, Role::Order)?;
    }
    Ok((order, sources))
}
// Keep the existing arena-internal index representation; these are not authored IDs.
pub(super) fn tap_reads(
    taps: &[crate::plan::TapTarget],
) -> Result<Vec<usize>, PreparationStorageError> {
    let mut rows = reserve(taps.len(), Role::TapReads)?;
    for tap in taps {
        push(&mut rows, tap.region.index(), Role::TapReads)?;
    }
    Ok(rows)
}
pub(super) fn state_rows(
    ir: &GraphIr,
    node_slots: &lookup::NodeBindings<NodeSlot>,
) -> Result<(Vec<StateRow>, Vec<StateRow>), PreparationStorageError> {
    let mut all = 0_usize;
    let mut nonvoice = 0_usize;
    for node in ir.nodes() {
        if ir.descriptor(node.kind()).is_some() {
            all = add(all, 1)?;
            if !node.scope().is_voice() {
                nonvoice = add(nonvoice, 1)?;
            }
        }
    }
    let mut authored = reserve(all, Role::Authored)?;
    for (id, slot) in node_slots.entries() {
        if let Some(scope) = ir.scope_of(id) {
            push(&mut authored, (id, scope, slot), Role::Authored)?;
        }
    }
    authored.sort_unstable_by_key(|(id, _, _)| *id);
    let mut non_voice = reserve(nonvoice, Role::NonVoice)?;
    for row in authored
        .iter()
        .copied()
        .filter(|(_, scope, _)| !scope.is_voice())
    {
        push(&mut non_voice, row, Role::NonVoice)?;
    }
    Ok((authored, non_voice))
}
#[cfg(test)]
pub(super) mod tests;
