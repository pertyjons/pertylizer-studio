//! Cold fixed IR assembly and build workspace. Nested input resources are separate.
use super::*;
use std::alloc::Layout;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IrStorageError {
    #[error("IR storage layout overflows")]
    Layout,
    #[error("IR storage allocation refused for {0}")]
    Allocation(&'static str),
    #[error("IR storage capacity violated for {0}")]
    Capacity(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct IrStorageEntries(usize);
impl IrStorageEntries {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct IrStorageShape {
    pub nodes: IrStorageEntries,
    pub edges: IrStorageEntries,
    pub tunings: IrStorageEntries,
    pub samples: IrStorageEntries,
    pub maps: IrStorageEntries,
    pub modulations: IrStorageEntries,
    pub scripts: IrStorageEntries,
    pub declared_programs: IrStorageEntries,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IrBuildStorageQuote {
    shape: IrStorageShape,
    programs: usize,
    incoming: usize,
    pending: usize,
    prepass: usize,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl IrBuildStorageQuote {
    /// Layout only; incoming IR vectors, declarations and nested resources are separate.
    pub fn for_shape(shape: IrStorageShape) -> Result<Self, IrStorageError> {
        let programs = if shape.scripts.get() > 0 {
            shape
                .declared_programs
                .get()
                .checked_add(shape.scripts.get())
                .ok_or(IrStorageError::Layout)?
        } else {
            0
        };
        let (incoming, pending, prepass) = if shape.modulations.get() > 0 {
            (
                shape.edges.get(),
                shape
                    .modulations
                    .get()
                    .checked_add(shape.edges.get())
                    .ok_or(IrStorageError::Layout)?,
                shape.nodes.get(),
            )
        } else {
            (0, 0, 0)
        };
        let analysis = IrResourceStorageQuote::for_shape(shape)?;
        let old_retained = add(
            bytes::<(NodeId, ModulationId)>(prepass)?,
            bytes::<IrProgram>(programs)?,
        )?;
        let retained = add(old_retained, analysis.retained_backing_bound())?;
        let mut construction = add(old_retained, analysis.construction_backing_bound())?;
        for term in [
            bytes::<KindEntry>(shape.nodes.get())?,
            bytes::<IdentityEntry<crate::logical::LogicalNodeIdentity>>(shape.scripts.get())?,
            bytes::<IdentityEntry<crate::logical::DerivedNodeIdentity>>(shape.nodes.get())?,
            bytes::<IdentityEntry<crate::logical::LogicalNodeIdentity>>(shape.nodes.get())?,
            bytes::<Incoming>(incoming)?,
            bytes::<(NodeId, ModulationId)>(pending)?,
            bytes::<Option<ModulationId>>(prepass)?,
        ] {
            construction = add(construction, term)?;
        }
        Ok(Self {
            shape,
            programs,
            incoming,
            pending,
            prepass,
            construction,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IrStorageQuote {
    shape: IrStorageShape,
    builder: PreparedBytes,
    build: IrBuildStorageQuote,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl IrStorageQuote {
    /// Fixed assembly backing only; nested inputs and other declaration arrays are separate.
    pub fn for_shape(shape: IrStorageShape) -> Result<Self, IrStorageError> {
        let mut builder = PreparedBytes::NONE;
        for term in [
            bytes::<IrNode>(shape.nodes.get())?,
            bytes::<IrEdge>(shape.edges.get())?,
            bytes::<ScopeTuning>(shape.tunings.get())?,
            bytes::<PreparedSample>(shape.samples.get())?,
            bytes::<SampleMap>(shape.maps.get())?,
            bytes::<IrModulation>(shape.modulations.get())?,
            bytes::<crate::script::ScriptProgram>(shape.scripts.get())?,
        ] {
            builder = add(builder, term)?;
        }
        let build = IrBuildStorageQuote::for_shape(shape)?;
        Ok(Self {
            shape,
            builder,
            build,
            construction: add(builder, build.construction)?,
            retained: add(builder, build.retained)?,
        })
    }
    pub const fn shape(self) -> IrStorageShape {
        self.shape
    }
    pub const fn builder_backing_bound(self) -> PreparedBytes {
        self.builder
    }
    pub const fn build_quote(self) -> IrBuildStorageQuote {
        self.build
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(super) fn bytes<T>(n: usize) -> Result<PreparedBytes, IrStorageError> {
    let layout = Layout::array::<T>(n).map_err(|_| IrStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| IrStorageError::Layout)
}
pub(super) fn add(a: PreparedBytes, b: PreparedBytes) -> Result<PreparedBytes, IrStorageError> {
    a.get()
        .checked_add(b.get())
        .map(PreparedBytes::measured)
        .ok_or(IrStorageError::Layout)
}
pub(super) fn reserve<T>(n: usize, name: &'static str) -> Result<Vec<T>, IrStorageError> {
    reserve_with(n, name, |out, count| out.try_reserve_exact(count))
}
pub(super) fn reserve_with<T>(
    n: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, IrStorageError> {
    let _layout = bytes::<T>(n)?;
    #[cfg(test)]
    if n > 0 && faults::refuse() {
        return Err(IrStorageError::Allocation(name));
    }
    let mut out = Vec::new();
    allocate(&mut out, n).map_err(|_| IrStorageError::Allocation(name))?;
    if !out.is_empty() || (size_of::<T>() != 0 && out.capacity() != n) {
        return Err(IrStorageError::Capacity(name));
    }
    Ok(out)
}
pub(super) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), IrStorageError> {
    if out.len() == out.capacity() {
        return Err(IrStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
pub(super) fn record<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
    fixed: bool,
    fault: &mut Option<IrStorageError>,
) {
    if fault.is_some() {
        return;
    }
    if fixed {
        if let Err(error) = push(out, value, name) {
            *fault = Some(error);
        }
    } else {
        out.push(value);
    }
}
#[derive(Debug, Clone, Copy)]
struct KindEntry {
    id: NodeId,
    position: usize,
    kind: IrNodeKind,
}
#[derive(Debug, Clone, Copy)]
pub(super) struct IdentityEntry<K> {
    pub(super) key: K,
    pub(super) node: NodeId,
    pub(super) position: usize,
}
pub(super) fn first_duplicate<K: Copy + Ord>(
    entries: &mut [IdentityEntry<K>],
) -> Option<(K, NodeId, NodeId)> {
    entries.sort_unstable_by_key(|entry| (entry.key, entry.position));
    entries
        .windows(2)
        .filter(|pair| pair[0].key == pair[1].key)
        .min_by_key(|pair| pair[1].position)
        .map(|pair| (pair[0].key, pair[0].node, pair[1].node))
}
#[derive(Debug, Clone, Copy)]
struct Incoming {
    target: NodeId,
    source: NodeId,
    position: usize,
}
pub(super) struct Workspace {
    kinds: Vec<KindEntry>,
    pub(super) logical_scripts: Vec<IdentityEntry<crate::logical::LogicalNodeIdentity>>,
    pub(super) derived: Vec<IdentityEntry<crate::logical::DerivedNodeIdentity>>,
    pub(super) logical_nodes: Vec<IdentityEntry<crate::logical::LogicalNodeIdentity>>,
    incoming: Vec<Incoming>,
    pending: Vec<(NodeId, ModulationId)>,
    visited: Vec<Option<ModulationId>>,
    prepass: Vec<(NodeId, ModulationId)>,
    pub(super) programs: Vec<IrProgram>,
}
impl Workspace {
    pub(super) fn new(shape: IrStorageShape) -> Result<Self, IrStorageError> {
        let q = IrBuildStorageQuote::for_shape(shape)?;
        Ok(Self {
            kinds: reserve(shape.nodes.get(), "node kinds")?,
            logical_scripts: reserve(shape.scripts.get(), "logical Scripts")?,
            derived: reserve(shape.nodes.get(), "derived identities")?,
            logical_nodes: reserve(shape.nodes.get(), "logical identities")?,
            incoming: reserve(q.incoming, "incoming cables")?,
            pending: reserve(q.pending, "modulation pending")?,
            visited: reserve(q.prepass, "modulation visited")?,
            prepass: reserve(q.prepass, "modulation prepass")?,
            programs: reserve(q.programs, "normalized Script work")?,
        })
    }
    pub(super) fn prepare_kinds(&mut self, nodes: &[IrNode]) -> Result<(), IrError> {
        for (position, node) in nodes.iter().enumerate() {
            push(
                &mut self.kinds,
                KindEntry {
                    id: node.id(),
                    kind: node.kind(),
                    position,
                },
                "node kinds",
            )?;
        }
        self.kinds
            .sort_unstable_by_key(|entry| (entry.id, entry.position));
        if let Some(pair) = self
            .kinds
            .windows(2)
            .filter(|p| p[0].id == p[1].id)
            .min_by_key(|p| p[1].position)
        {
            return Err(IrError::DuplicateNode { id: pair[1].id });
        }
        Ok(())
    }
    pub(super) fn kind(&self, id: NodeId) -> Option<IrNodeKind> {
        self.kinds
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .and_then(|i| self.kinds.get(i))
            .map(|entry| entry.kind)
    }
    pub(super) fn prepass(
        &mut self,
        edges: &[IrEdge],
        modulations: &[IrModulation],
    ) -> Result<Vec<(NodeId, ModulationId)>, IrStorageError> {
        if modulations.is_empty() {
            return Ok(std::mem::take(&mut self.prepass));
        }
        for (position, edge) in edges.iter().enumerate() {
            push(
                &mut self.incoming,
                Incoming {
                    target: edge.to().0,
                    source: edge.from().0,
                    position,
                },
                "incoming cables",
            )?;
        }
        self.incoming
            .sort_unstable_by_key(|entry| (entry.target, entry.position));
        for _ in &self.kinds {
            push(&mut self.visited, None, "modulation visited")?;
        }
        for modulation in modulations.iter().rev() {
            if !modulation.runs_in_prepass() {
                continue;
            }
            push(
                &mut self.pending,
                (modulation.source_node(), modulation.id()),
                "modulation pending",
            )?;
        }
        while let Some((node, modulation)) = self.pending.pop() {
            let index = self
                .kinds
                .binary_search_by_key(&node, |entry| entry.id)
                .map_err(|_| IrStorageError::Capacity("prepass node index"))?;
            let visited = self
                .visited
                .get_mut(index)
                .ok_or(IrStorageError::Capacity("prepass marker index"))?;
            if visited.is_some() {
                continue;
            }
            *visited = Some(modulation);
            let start = self.incoming.partition_point(|entry| entry.target < node);
            let end = self.incoming.partition_point(|entry| entry.target <= node);
            for entry in &self.incoming[start..end] {
                push(
                    &mut self.pending,
                    (entry.source, modulation),
                    "modulation pending",
                )?;
            }
        }
        for (index, kind) in self.kinds.iter().enumerate() {
            if let Some(modulation) = self.visited.get(index).copied().flatten() {
                push(
                    &mut self.prepass,
                    (kind.id, modulation),
                    "modulation prepass",
                )?;
            }
        }
        Ok(std::mem::take(&mut self.prepass))
    }
}
#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const{Cell::new(None)};}
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|v| match v.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                v.set(Some(n - 1));
                false
            }
        })
    }
    pub(in super::super) fn after<T>(n: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some(n))));
        let value = body();
        drop(reset);
        value
    }
}
