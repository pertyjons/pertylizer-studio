//! Measure and format text at its exact size.
use super::*;

pub(super) struct Count {
    pub(super) bytes: usize,
    pub(super) max: usize,
}
impl fmt::Write for Count {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.bytes = self
            .bytes
            .checked_add(value.len())
            .filter(|x| *x <= self.max)
            .ok_or(fmt::Error)?;
        Ok(())
    }
}
pub(super) fn formatted_len(
    value: &impl fmt::Display,
    maximum: usize,
) -> Result<usize, PortableScriptStorageError> {
    let mut count = Count {
        bytes: 0,
        max: maximum,
    };
    write!(count, "{value}")
        .map_err(|_| PortableScriptStorageError::Capacity("compiler formatted message"))?;
    Ok(count.bytes)
}
struct Exact<'a> {
    out: &'a mut String,
}
impl fmt::Write for Exact<'_> {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if value.len() > self.out.capacity().saturating_sub(self.out.len()) {
            return Err(fmt::Error);
        }
        self.out.push_str(value);
        Ok(())
    }
}
pub(super) fn formatted(
    value: &impl fmt::Display,
    length: usize,
) -> Result<String, PortableScriptStorageError> {
    formatted_with(value, length, |out, n| out.try_reserve_exact(n))
}
pub(super) fn formatted_with(
    value: &impl fmt::Display,
    length: usize,
    allocate: impl FnOnce(&mut String, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<String, PortableScriptStorageError> {
    let _layout = bytes::<u8>(length)?;
    let mut out = String::new();
    allocate(&mut out, length)
        .map_err(|_| PortableScriptStorageError::Allocation("compiler formatted text"))?;
    if out.capacity() != length {
        return Err(PortableScriptStorageError::Capacity(
            "compiler formatted grant",
        ));
    }
    write!(Exact { out: &mut out }, "{value}")
        .map_err(|_| PortableScriptStorageError::Capacity("compiler formatted write"))?;
    if out.len() != length {
        return Err(PortableScriptStorageError::Capacity(
            "compiler formatted length",
        ));
    }
    Ok(out)
}
