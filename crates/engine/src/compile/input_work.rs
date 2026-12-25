//! Flat, checked input/output work arrays; no nested allocation or plan retention.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use crate::ir::{EdgeId, ExecutionScope, GraphIr, NodeId};
use crate::latency::PathLatencies;
use crate::node::kernels::MAX_INPUTS;
use crate::plan::BufferSlot;
use crate::quantities::PreparedBytes;
use crate::time::FrameCount;
use crate::validate::PortDirection;

const STORAGE: StorageContext = StorageContext::new(PreparationStage::LoweringInputs);

/// Seven count bounds for eight simultaneous arrays: inputs and outputs share a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct InputWorkShape {
    voice_nodes: PreparationEntries,
    voice_buffers: PreparationEntries,
    aligned_edges: PreparationEntries,
    aligned_buffers: PreparationEntries,
    sources: PreparationEntries,
    instances: PreparationEntries,
    additional: PreparationEntries,
}
impl InputWorkShape {
    pub const fn new(
        voice_nodes: PreparationEntries,
        voice_buffers: PreparationEntries,
        aligned_edges: PreparationEntries,
        aligned_buffers: PreparationEntries,
        sources: PreparationEntries,
        instances: PreparationEntries,
        additional: PreparationEntries,
    ) -> Self {
        Self {
            voice_nodes,
            voice_buffers,
            aligned_edges,
            aligned_buffers,
            sources,
            instances,
            additional,
        }
    }
    /// Count the same immutable IR and latency analysis without allocation or DSP.
    /// The schedule quote separately validates complete eligible latency coverage.
    pub fn for_graph(ir: &GraphIr, paths: &PathLatencies) -> Result<Self, PreparationStorageError> {
        let (mut voice_nodes, mut voice_buffers, mut instances) = (0_usize, 0_usize, 0_usize);
        for node in ir.nodes() {
            if ir.descriptor(node.kind()).is_some() {
                let count = scope_instances(ir, node.scope())?;
                instances = instances.max(count);
                if node.scope().is_voice() {
                    voice_nodes = add(voice_nodes, 1)?;
                    voice_buffers = add(voice_buffers, count)?;
                }
            }
        }
        check_latency_order(paths.edges().iter().map(|row| row.edge()))?;
        let (mut aligned_edges, mut aligned_buffers, mut additional) = (0_usize, 0_usize, 0_usize);
        for edge in ir.edges() {
            let target = ir
                .node(edge.to().0)
                .ok_or_else(|| STORAGE.capacity("input edge target"))?;
            let count = scope_instances(ir, target.scope())?;
            if compensated(paths, edge.id()) {
                aligned_edges = add(aligned_edges, 1)?;
                aligned_buffers = add(aligned_buffers, count)?;
            }
            let ports = ir.descriptor(target.kind()).map_or(0, |descriptor| {
                descriptor
                    .ports
                    .iter()
                    .filter(|port| {
                        port.direction() == PortDirection::Input && port.id() == edge.to().1
                    })
                    .count()
            });
            // Even One ports and declarations beyond MAX_INPUTS can append extra inputs.
            additional = add(additional, mul(ports, count)?)?;
        }
        if aligned_edges
            != paths
                .edges()
                .iter()
                .filter(|row| row.compensation() != FrameCount::ZERO)
                .count()
        {
            return Err(STORAGE.capacity("unknown compensated input edge"));
        }
        Ok(Self::new(
            PreparationEntries::new(voice_nodes),
            PreparationEntries::new(voice_buffers),
            PreparationEntries::new(aligned_edges),
            PreparationEntries::new(aligned_buffers),
            PreparationEntries::new(if aligned_edges == 0 { 0 } else { instances }),
            PreparationEntries::new(instances),
            PreparationEntries::new(additional),
        ))
    }
}
const fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::LoweringInputs,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}
fn scope_instances(ir: &GraphIr, scope: ExecutionScope) -> Result<usize, PreparationStorageError> {
    usize::try_from(ir.scope_voice_instances(scope).get()).map_err(|_| layout())
}
fn compensated(paths: &PathLatencies, edge: EdgeId) -> bool {
    paths
        .edges()
        .binary_search_by_key(&edge, |row| row.edge())
        .ok()
        .and_then(|at| paths.edges().get(at))
        .is_some_and(|row| row.compensation() != FrameCount::ZERO)
}
fn check_latency_order(ids: impl Iterator<Item = EdgeId>) -> Result<(), PreparationStorageError> {
    let mut previous = None;
    for id in ids {
        if previous.is_some_and(|last| last >= id) {
            return Err(STORAGE.capacity("input latency order"));
        }
        previous = Some(id);
    }
    Ok(())
}

/// Full eight-array overlap; IR, other owners, inline headers and allocator overhead excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct InputWorkStorageQuote {
    backing: PreparedBytes,
}
impl InputWorkStorageQuote {
    pub fn for_shape(shape: InputWorkShape) -> Result<Self, PreparationStorageError> {
        let mut backing = PreparedBytes::NONE;
        for bytes in [
            STORAGE.bytes::<VoiceRow>(shape.voice_nodes.get())?,
            STORAGE.bytes::<BufferSlot>(shape.voice_buffers.get())?,
            STORAGE.bytes::<AlignedRow>(shape.aligned_edges.get())?,
            STORAGE.bytes::<BufferSlot>(shape.aligned_buffers.get())?,
            STORAGE.bytes::<(usize, BufferSlot)>(shape.sources.get())?,
            STORAGE.bytes::<BoundInput>(shape.instances.get())?,
            STORAGE.bytes::<BufferSlot>(shape.additional.get())?,
            STORAGE.bytes::<BufferSlot>(shape.instances.get())?,
        ] {
            backing = STORAGE.add(backing, bytes)?;
        }
        Ok(Self { backing })
    }
    pub fn for_graph(ir: &GraphIr, paths: &PathLatencies) -> Result<Self, PreparationStorageError> {
        Self::for_shape(InputWorkShape::for_graph(ir, paths)?)
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        PreparedBytes::NONE
    }
}

/// Internal physical array offsets, never authored identities or virtual buffer values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) struct Span {
    start: PreparationEntries,
    end: PreparationEntries,
}
impl Span {
    fn from_len(start: usize, len: usize) -> Result<Self, PreparationStorageError> {
        Ok(Self {
            start: PreparationEntries::new(start),
            end: PreparationEntries::new(add(start, len)?),
        })
    }
    fn slice<T>(self, values: &[T]) -> Result<&[T], PreparationStorageError> {
        values
            .get(self.start.get()..self.end.get())
            .ok_or_else(|| STORAGE.capacity("input work span"))
    }
    fn prefix(self, len: PreparationEntries) -> Result<Self, PreparationStorageError> {
        let selected = Self::from_len(self.start.get(), len.get())?;
        if selected.end.get() > self.end.get() || self.start.get() > self.end.get() {
            return Err(STORAGE.capacity("input work published length"));
        }
        Ok(selected)
    }
}
struct VoiceRow {
    id: NodeId,
    capacity: Span,
    published: Option<PreparationEntries>,
}
pub(super) struct VoiceOutputs {
    index: Vec<VoiceRow>,
    payload: Vec<BufferSlot>,
}
impl VoiceOutputs {
    pub(super) fn get(
        &self,
        id: &NodeId,
    ) -> Result<Option<&[BufferSlot]>, PreparationStorageError> {
        let Some(row) = self
            .index
            .binary_search_by_key(id, |row| row.id)
            .ok()
            .and_then(|at| self.index.get(at))
        else {
            return Ok(None);
        };
        row.published
            .map(|len| row.capacity.prefix(len)?.slice(&self.payload))
            .transpose()
    }
    pub(super) fn insert(
        &mut self,
        id: NodeId,
        values: &[BufferSlot],
    ) -> Result<(), PreparationStorageError> {
        let at = self
            .index
            .binary_search_by_key(&id, |row| row.id)
            .map_err(|_| STORAGE.capacity("voice output identity"))?;
        let row = self
            .index
            .get_mut(at)
            .ok_or_else(|| STORAGE.capacity("voice output identity"))?;
        let len = PreparationEntries::new(values.len());
        let span = row.capacity.prefix(len)?;
        let destination = self
            .payload
            .get_mut(span.start.get()..span.end.get())
            .ok_or_else(|| STORAGE.capacity("voice output payload"))?;
        // The checked prefix has exactly values.len() entries.
        destination.copy_from_slice(values);
        row.published = Some(len);
        Ok(())
    }
}
struct AlignedRow {
    target: NodeId,
    edge: EdgeId,
    capacity: Span,
    published: Option<PreparationEntries>,
}
pub(super) struct Aligned {
    index: Vec<AlignedRow>,
    payload: Vec<BufferSlot>,
    active: Option<NodeId>,
}
impl Aligned {
    pub(super) fn begin_node(&mut self, target: NodeId) -> Result<(), PreparationStorageError> {
        let start = self.index.partition_point(|row| row.target < target);
        let end = self.index.partition_point(|row| row.target <= target);
        for row in self
            .index
            .get_mut(start..end)
            .ok_or_else(|| STORAGE.capacity("aligned target group"))?
        {
            row.published = None;
        }
        self.active = Some(target);
        Ok(())
    }
    fn position(&self, edge: EdgeId) -> Option<usize> {
        let target = self.active?;
        self.index
            .binary_search_by_key(&(target, edge), |row| (row.target, row.edge))
            .ok()
    }
    pub(super) fn get(
        &self,
        edge: &EdgeId,
    ) -> Result<Option<&[BufferSlot]>, PreparationStorageError> {
        let Some(row) = self.position(*edge).and_then(|at| self.index.get(at)) else {
            return Ok(None);
        };
        row.published
            .map(|len| row.capacity.prefix(len)?.slice(&self.payload))
            .transpose()
    }
    pub(super) fn begin(
        &mut self,
        edge: EdgeId,
    ) -> Result<AlignedWriter<'_>, PreparationStorageError> {
        let at = self
            .position(edge)
            .ok_or_else(|| STORAGE.capacity("aligned edge identity"))?;
        let row = self
            .index
            .get_mut(at)
            .ok_or_else(|| STORAGE.capacity("aligned edge identity"))?;
        let values = self
            .payload
            .get_mut(row.capacity.start.get()..row.capacity.end.get())
            .ok_or_else(|| STORAGE.capacity("aligned payload"))?;
        row.published = None;
        Ok(AlignedWriter {
            values,
            published: &mut row.published,
            len: 0,
        })
    }
}
#[must_use]
pub(super) struct AlignedWriter<'a> {
    values: &'a mut [BufferSlot],
    published: &'a mut Option<PreparationEntries>,
    len: usize,
}
impl AlignedWriter<'_> {
    pub(super) const fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub(super) fn push(&mut self, value: BufferSlot) -> Result<(), PreparationStorageError> {
        let next = add(self.len, 1)?;
        let slot = self
            .values
            .get_mut(self.len)
            .ok_or_else(|| STORAGE.capacity("aligned buffer capacity"))?;
        *slot = value;
        self.len = next;
        Ok(())
    }
    pub(super) fn finish(self) {
        *self.published = Some(PreparationEntries::new(self.len));
    }
}

pub(super) struct Scratch<T> {
    rows: Vec<T>,
    role: &'static str,
}
impl<T> Scratch<T> {
    fn new(count: PreparationEntries, role: &'static str) -> Result<Self, PreparationStorageError> {
        Ok(Self {
            rows: STORAGE.reserve(count.get(), role)?,
            role,
        })
    }
    pub(super) fn clear(&mut self) {
        self.rows.clear();
    }
    pub(super) fn push(&mut self, value: T) -> Result<(), PreparationStorageError> {
        STORAGE.push(&mut self.rows, value, self.role)
    }
    pub(super) fn rows(&self) -> &[T] {
        &self.rows
    }
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn mark(&self) -> PreparationEntries {
        PreparationEntries::new(self.rows.len())
    }
    pub(super) fn span_from(
        &self,
        start: PreparationEntries,
    ) -> Result<Span, PreparationStorageError> {
        let span = Span {
            start,
            end: self.mark(),
        };
        let _ = span.slice(&self.rows)?;
        Ok(span)
    }
    pub(super) fn slice(&self, span: Span) -> Result<&[T], PreparationStorageError> {
        span.slice(&self.rows)
    }
}
#[derive(Clone, Copy)]
pub(super) struct BoundInput {
    pub(super) inputs: [Option<BufferSlot>; MAX_INPUTS],
    pub(super) additional: Span,
}
pub(super) fn resolve(
    first: &mut Option<BufferSlot>,
    additional: &mut Scratch<BufferSlot>,
    buffer: BufferSlot,
) -> Result<(), PreparationStorageError> {
    if first.is_some() {
        additional.push(buffer)?;
    } else {
        *first = Some(buffer);
    }
    Ok(())
}
pub(super) fn paired<'a>(
    bound: &'a Scratch<BoundInput>,
    outs: &'a Scratch<BufferSlot>,
) -> Result<impl Iterator<Item = (BoundInput, BufferSlot)> + 'a, PreparationStorageError> {
    if bound.len() != outs.len() {
        return Err(STORAGE.capacity("input/output row count"));
    }
    Ok(bound
        .rows()
        .iter()
        .copied()
        .zip(outs.rows().iter().copied()))
}
pub(super) struct Work {
    pub(super) voice_slots: VoiceOutputs,
    pub(super) aligned: Aligned,
    pub(super) compensation_sources: Scratch<(usize, BufferSlot)>,
    pub(super) bound: Scratch<BoundInput>,
    pub(super) additional: Scratch<BufferSlot>,
    pub(super) outs: Scratch<BufferSlot>,
}
impl Work {
    pub(super) fn new(
        ir: &GraphIr,
        paths: &PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(ir, paths, InputWorkShape::for_graph(ir, paths)?)
    }
    fn for_shape(
        ir: &GraphIr,
        paths: &PathLatencies,
        shape: InputWorkShape,
    ) -> Result<Self, PreparationStorageError> {
        let _quote = InputWorkStorageQuote::for_shape(shape)?;
        let mut work = Self {
            voice_slots: VoiceOutputs {
                index: STORAGE.reserve(shape.voice_nodes.get(), "voice output index")?,
                payload: STORAGE.filled(
                    shape.voice_buffers.get(),
                    BufferSlot::new(0),
                    "voice output buffers",
                )?,
            },
            aligned: Aligned {
                index: STORAGE.reserve(shape.aligned_edges.get(), "aligned edge index")?,
                payload: STORAGE.filled(
                    shape.aligned_buffers.get(),
                    BufferSlot::new(0),
                    "aligned buffers",
                )?,
                active: None,
            },
            compensation_sources: Scratch::new(shape.sources, "compensation sources")?,
            bound: Scratch::new(shape.instances, "bound input rows")?,
            additional: Scratch::new(shape.additional, "additional input buffers")?,
            outs: Scratch::new(shape.instances, "authored output buffers")?,
        };
        let mut at = 0;
        for node in ir.nodes() {
            if node.scope().is_voice() && ir.descriptor(node.kind()).is_some() {
                let capacity = Span::from_len(at, scope_instances(ir, node.scope())?)?;
                let _ = capacity.slice(&work.voice_slots.payload)?;
                at = capacity.end.get();
                STORAGE.push(
                    &mut work.voice_slots.index,
                    VoiceRow {
                        id: node.id(),
                        capacity,
                        published: None,
                    },
                    "voice output index",
                )?;
            }
        }
        work.voice_slots.index.sort_unstable_by_key(|row| row.id);
        if work
            .voice_slots
            .index
            .windows(2)
            .any(|pair| pair[0].id == pair[1].id)
        {
            return Err(STORAGE.capacity("duplicate voice output identity"));
        }
        let mut at = 0;
        for edge in ir.edges() {
            if compensated(paths, edge.id()) {
                let target = ir
                    .node(edge.to().0)
                    .ok_or_else(|| STORAGE.capacity("input edge target"))?;
                let capacity = Span::from_len(at, scope_instances(ir, target.scope())?)?;
                let _ = capacity.slice(&work.aligned.payload)?;
                at = capacity.end.get();
                STORAGE.push(
                    &mut work.aligned.index,
                    AlignedRow {
                        target: target.id(),
                        edge: edge.id(),
                        capacity,
                        published: None,
                    },
                    "aligned edge index",
                )?;
            }
        }
        work.aligned
            .index
            .sort_unstable_by_key(|row| (row.target, row.edge));
        if work
            .aligned
            .index
            .windows(2)
            .any(|pair| (pair[0].target, pair[0].edge) == (pair[1].target, pair[1].edge))
        {
            return Err(STORAGE.capacity("duplicate aligned identity"));
        }
        Ok(work)
    }
}

#[cfg(test)]
mod tests;
