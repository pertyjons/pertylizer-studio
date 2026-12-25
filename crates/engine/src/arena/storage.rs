//! Full arena assignment backing; ops, widths, taps and later plan ownership are separate.
use super::*;
use crate::quantities::PreparedBytes;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ArenaStorageQuote {
    buffers: PreparationEntries,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl ArenaStorageQuote {
    pub fn for_buffers(buffers: PreparationEntries) -> Result<Self, PreparationStorageError> {
        let n = buffers.get();
        let mut retained = PreparedBytes::NONE;
        for term in [
            STORAGE.bytes::<BufferRegion>(n)?,
            STORAGE.bytes::<BufferSlot>(n)?,
            STORAGE.bytes::<Chain>(n)?,
            STORAGE.bytes::<usize>(n)?,
        ] {
            retained = STORAGE.add(retained, term)?;
        }
        let mut construction = retained;
        for term in [
            STORAGE.bytes::<(usize, usize)>(n)?,
            STORAGE.bytes::<usize>(n)?,
            STORAGE.bytes::<Option<usize>>(n)?,
            STORAGE.bytes::<usize>(n)?,
            STORAGE.bytes::<usize>(n)?,
            STORAGE.bytes::<BufferRegion>(n)?,
            STORAGE.bytes::<Reverse<(usize, usize, usize)>>(n)?,
            STORAGE.bytes::<BufferRegion>(n)?,
        ] {
            construction = STORAGE.add(construction, term)?;
        }
        #[cfg(debug_assertions)]
        for term in [
            STORAGE.bytes::<usize>(n)?,
            STORAGE.bytes::<(usize, usize, usize, usize)>(n)?,
        ] {
            construction = STORAGE.add(construction, term)?;
        }
        Ok(Self {
            buffers,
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
    pub const fn buffers(self) -> PreparationEntries {
        self.buffers
    }
}
