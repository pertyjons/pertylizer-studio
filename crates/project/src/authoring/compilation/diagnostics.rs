//! Reserved cold diagnostic construction for selected managed hosts.
use super::{RuntimeDiagnostic, RuntimeDiagnosticCode, RuntimeDiagnostics, RuntimeFailure};
use crate::authoring::recording::{RuntimeBytes, RuntimeStorage, RuntimeStorageError};
use std::{
    alloc::Layout,
    fmt::{self, Write},
    sync::atomic::AtomicUsize,
};
use thiserror::Error;

const TRUNCATION: &str = " [diagnostic truncated]";
const EMPTY_FAILURE: &str = "Native compilation failed without diagnostic text";
const FORMAT_FAILURE: &str = "Native diagnostic formatting failed";

/// Maximum UTF-8 bytes in one managed diagnostic, including any truncation marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeDiagnosticTextLimit(usize);
impl RuntimeDiagnosticTextLimit {
    pub fn try_new(bytes: usize) -> Result<Self, RuntimeDiagnosticStorageError> {
        let minimum = TRUNCATION
            .len()
            .max(EMPTY_FAILURE.len())
            .max(FORMAT_FAILURE.len());
        if bytes < minimum || bytes > isize::MAX.unsigned_abs() {
            return Err(RuntimeDiagnosticStorageError::TextLimit);
        }
        Ok(Self(bytes))
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RuntimeDiagnosticStorageError {
    #[error("diagnostic text limit cannot hold the required marker/fallbacks or is unindexable")]
    TextLimit,
    #[error(transparent)]
    Storage(#[from] RuntimeStorageError),
    #[error("diagnostic allocation failed for {0}")]
    Allocation(&'static str),
    #[error("diagnostic allocation capacity exceeds its reserved quote for {0}")]
    Capacity(&'static str),
}

/// One preallocated diagnostic. Reserve before consuming a compilation ticket.
/// Formatting and conversion do not grow storage. A formatter must itself avoid
/// allocations; this wrapper bounds its output, not arbitrary Display code.
#[derive(Debug)]
#[must_use]
pub struct RuntimeDiagnosticBuffer {
    limit: RuntimeDiagnosticTextLimit,
    diagnostics: RuntimeDiagnostics,
}
impl RuntimeDiagnosticBuffer {
    /// Supported-build Rust payload/capacity bound, excluding allocator metadata.
    /// Includes the eventual shared RuntimeFailure and transient wrapper header.
    pub fn storage_bytes(
        limit: RuntimeDiagnosticTextLimit,
    ) -> Result<RuntimeBytes, RuntimeStorageError> {
        let failure = Layout::new::<[AtomicUsize; 2]>()
            .extend(Layout::new::<RuntimeFailure>())
            .map_err(|_| RuntimeStorageError::Overflow)?
            .0
            .pad_to_align()
            .size();
        // A last failure reader may retain the loan after the backend's base
        // charge is gone, so each body also prices its complete ledger view.
        let ledger = usize::try_from(RuntimeStorage::fixed_bytes()?.as_u64())
            .map_err(|_| RuntimeStorageError::Overflow)?;
        let bytes = size_of::<Self>()
            .checked_add(size_of::<RuntimeDiagnostic>())
            .and_then(|n| n.checked_add(limit.get()))
            .and_then(|n| n.checked_add(failure))
            .and_then(|n| n.checked_add(ledger))
            .ok_or(RuntimeStorageError::Overflow)?;
        Ok(RuntimeBytes::new(
            u64::try_from(bytes).map_err(|_| RuntimeStorageError::Overflow)?,
        ))
    }

    pub fn reserve(
        storage: &RuntimeStorage,
        limit: RuntimeDiagnosticTextLimit,
    ) -> Result<Self, RuntimeDiagnosticStorageError> {
        let reservation = storage.reserve_diagnostic(Self::storage_bytes(limit)?)?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(1)
            .map_err(|_| RuntimeDiagnosticStorageError::Allocation("rows"))?;
        if rows.capacity() > 1 {
            return Err(RuntimeDiagnosticStorageError::Capacity("rows"));
        }
        let mut message = String::new();
        message
            .try_reserve_exact(limit.get())
            .map_err(|_| RuntimeDiagnosticStorageError::Allocation("text"))?;
        if message.capacity() > limit.get() {
            return Err(RuntimeDiagnosticStorageError::Capacity("text"));
        }
        rows.push(RuntimeDiagnostic {
            code: RuntimeDiagnosticCode::CompilationFailed,
            message,
        });
        Ok(Self {
            limit,
            diagnostics: RuntimeDiagnostics {
                rows,
                reservation: Some(reservation),
            },
        })
    }

    /// Consumes the reserved buffer into a readable refusal. UTF-8 loss is
    /// explicitly marked; empty output and formatting failure have distinct text.
    pub fn finish(
        mut self,
        code: RuntimeDiagnosticCode,
        error: &impl fmt::Display,
    ) -> RuntimeDiagnostics {
        // The only constructor installs exactly one row. Iteration keeps this
        // cold conversion panic-free without an unchecked indexing assumption.
        for row in &mut self.diagnostics.rows {
            row.code = code;
            let mut writer = BoundedWriter {
                text: &mut row.message,
                limit: self.limit,
                truncated: false,
            };
            let result = write!(writer, "{error}");
            if result.is_err() {
                writer.text.clear();
                writer.text.push_str(FORMAT_FAILURE);
            } else if writer.truncated {
                writer.text.push_str(TRUNCATION);
            } else if writer.text.trim().is_empty() {
                writer.text.clear();
                writer.text.push_str(EMPTY_FAILURE);
            }
        }
        self.diagnostics
    }
}

struct BoundedWriter<'a> {
    text: &'a mut String,
    limit: RuntimeDiagnosticTextLimit,
    truncated: bool,
}
impl Write for BoundedWriter<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.truncated {
            return Ok(());
        }
        let remaining = self.limit.get() - self.text.len();
        if text.len() <= remaining {
            self.text.push_str(text);
            return Ok(());
        }
        let prefix_limit = self.limit.get() - TRUNCATION.len();
        let original_len = self.text.len();
        let mut retained = original_len.min(prefix_limit);
        while !self.text.is_char_boundary(retained) {
            retained -= 1;
        }
        self.text.truncate(retained);
        // When an earlier chunk already filled the prefix, later chunks must
        // not fill a UTF-8 boundary gap with text from a different position.
        if original_len <= prefix_limit {
            let mut copied = text.len().min(prefix_limit - retained);
            while !text.is_char_boundary(copied) {
                copied -= 1;
            }
            self.text.push_str(&text[..copied]);
        }
        self.truncated = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
