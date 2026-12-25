//! Complete structural-validator backing; graph/program and compiler owners are separate.
use super::*;
use crate::quantities::PreparedBytes;
use std::alloc::Layout;
use thiserror::Error;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ValidationStorageError {
    #[error("validation backing layout overflows")]
    Layout,
    #[error("validation backing allocation refused for {0}")]
    Allocation(&'static str),
    #[error("validation backing capacity violated for {0}")]
    Capacity(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct ValidationEntries(usize);
impl ValidationEntries {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct ValidationStorageShape {
    pub nodes: ValidationEntries,
    pub edges: ValidationEntries,
    pub modulations: ValidationEntries,
    pub producers: ValidationEntries,
    pub scripts: ValidationEntries,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ValidationStorageQuote {
    shape: ValidationStorageShape,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl ValidationStorageQuote {
    pub fn for_graph(ir: &GraphIr) -> Result<Self, ValidationStorageError> {
        Self::for_shape(ValidationStorageShape {
            nodes: ValidationEntries::new(ir.nodes().len()),
            edges: ValidationEntries::new(ir.edges().len()),
            modulations: ValidationEntries::new(ir.modulations().len()),
            producers: ValidationEntries::new(ir.declarations().note_producers.len()),
            scripts: ValidationEntries::new(ir.scripts().len()),
        })
    }
    /// Sum of all phases is conservative; does not include the surrounding compiler.
    pub fn for_shape(shape: ValidationStorageShape) -> Result<Self, ValidationStorageError> {
        let n = shape.nodes.get();
        let e = shape.edges.get();
        let m = shape.modulations.get();
        let warning = usize::from(n > 0);
        let retained = add(
            add(bytes::<NodeId>(n)?, bytes::<EdgeConversion>(e)?)?,
            bytes::<CompileWarning>(warning)?,
        )?;
        let mut construction = retained;
        for term in [
            bytes::<u64>(shape.producers.get())?,
            bytes::<(NodeId, usize)>(n)?,
            bytes::<crate::node::metadata::DescriptorValues<'_, PortSpec>>(n)?,
            bytes::<CableAdjacency>(e)?,
            bytes::<IncomingCable>(e)?,
            bytes::<ModulationAdjacency>(m)?,
            bytes::<(ExecutionScope, usize, NodeId)>(n)?,
            bytes::<(ExecutionScope, usize, NodeId)>(n)?,
            bytes::<(NodeId, ExecutionScope)>(n)?,
            bytes::<Mark>(n)?,
            bytes::<(usize, usize)>(n)?,
            bytes::<NodeId>(if shape.scripts.get() > 0 { n } else { 0 })?,
        ] {
            construction = add(construction, term)?;
        }
        Ok(Self {
            shape,
            construction,
            retained,
        })
    }
    pub const fn shape(self) -> ValidationStorageShape {
        self.shape
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(super) fn bytes<T>(count: usize) -> Result<PreparedBytes, ValidationStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| ValidationStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| ValidationStorageError::Layout)
}
pub(super) fn add(
    a: PreparedBytes,
    b: PreparedBytes,
) -> Result<PreparedBytes, ValidationStorageError> {
    a.get()
        .checked_add(b.get())
        .map(PreparedBytes::measured)
        .ok_or(ValidationStorageError::Layout)
}
pub(super) fn reserve<T>(
    count: usize,
    what: &'static str,
) -> Result<Vec<T>, ValidationStorageError> {
    reserve_with(count, what, |out, n| out.try_reserve_exact(n))
}
pub(super) fn reserve_with<T>(
    count: usize,
    what: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, ValidationStorageError> {
    let _layout = bytes::<T>(count)?;
    #[cfg(test)]
    if count > 0 && faults::refuse() {
        return Err(ValidationStorageError::Allocation(what));
    }
    let mut out = Vec::new();
    allocate(&mut out, count).map_err(|_| ValidationStorageError::Allocation(what))?;
    if !out.is_empty() || (size_of::<T>() != 0 && out.capacity() != count) {
        return Err(ValidationStorageError::Capacity(what));
    }
    Ok(out)
}
pub(super) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    what: &'static str,
) -> Result<(), ValidationStorageError> {
    if out.len() == out.capacity() {
        return Err(ValidationStorageError::Capacity(what));
    }
    out.push(value);
    Ok(())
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
        let out = body();
        drop(reset);
        out
    }
}
