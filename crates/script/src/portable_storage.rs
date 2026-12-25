//! Portable lexer backings and a resource-error conduit for later compiler owners.
//! Parser/AST/compiler and compiled-program storage are not quoted here.
use crate::bytecode::MAX_SOURCE_LEN;
use crate::{diag::Diagnostic, lexer::Token, span::Span};
use std::{alloc::Layout, convert::Infallible};
macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}
count!(ScriptSourceBytes);
count!(ScriptTokenCount);
count!(ScriptDiagnosticCount);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ScriptStorageBytes(u64);
impl ScriptStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    pub(crate) fn add(self, other: Self) -> Result<Self, PortableScriptStorageError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(PortableScriptStorageError::Layout)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PortableScriptStorageError {
    #[error("portable Script source needs {required:?}, maximum is {maximum:?}")]
    SourceLength {
        required: ScriptSourceBytes,
        maximum: ScriptSourceBytes,
    },
    #[error("portable Script storage layout overflows")]
    Layout,
    #[error("portable Script storage allocation refused for {0}")]
    Allocation(&'static str),
    #[error("portable Script storage grant/capacity violated for {0}")]
    Capacity(&'static str),
}
pub(crate) const MAX_LEX_MESSAGE_BYTES: usize = "unterminated string literal".len();
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PortableLexStorageQuote {
    source: ScriptSourceBytes,
    tokens: ScriptTokenCount,
    diagnostics: ScriptDiagnosticCount,
    backing: ScriptStorageBytes,
}
impl PortableLexStorageQuote {
    pub fn for_source(source: &str) -> Result<Self, PortableScriptStorageError> {
        let n = source.len();
        if n > MAX_SOURCE_LEN {
            return Err(PortableScriptStorageError::SourceLength {
                required: ScriptSourceBytes(n),
                maximum: ScriptSourceBytes(MAX_SOURCE_LEN),
            });
        }
        let tokens = n.checked_add(1).ok_or(PortableScriptStorageError::Layout)?;
        let messages = n
            .checked_mul(MAX_LEX_MESSAGE_BYTES)
            .ok_or(PortableScriptStorageError::Layout)?;
        let backing = bytes::<Token>(tokens)?
            .add(bytes::<Diagnostic>(n)?)?
            .add(bytes::<u8>(n)?)?
            .add(bytes::<u8>(messages)?)?;
        Ok(Self {
            source: ScriptSourceBytes(n),
            tokens: ScriptTokenCount(tokens),
            diagnostics: ScriptDiagnosticCount(n),
            backing,
        })
    }
    pub const fn source_bytes(self) -> ScriptSourceBytes {
        self.source
    }
    pub const fn token_slots(self) -> ScriptTokenCount {
        self.tokens
    }
    pub const fn diagnostic_slots(self) -> ScriptDiagnosticCount {
        self.diagnostics
    }
    /// Lexer construction/output upper bound, including owned token/message text.
    /// Subsequent parser mutation of these vectors is a separate owner/method.
    pub const fn backing_bytes(self) -> ScriptStorageBytes {
        self.backing
    }
}
pub(crate) fn bytes<T>(count: usize) -> Result<ScriptStorageBytes, PortableScriptStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| PortableScriptStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(ScriptStorageBytes)
        .map_err(|_| PortableScriptStorageError::Layout)
}
pub(crate) fn reserve<T>(
    count: usize,
    name: &'static str,
) -> Result<Vec<T>, PortableScriptStorageError> {
    reserve_with(count, name, |out, n| out.try_reserve_exact(n))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, PortableScriptStorageError> {
    let _layout = bytes::<T>(count)?;
    let mut out = Vec::new();
    allocate(&mut out, count).map_err(|_| PortableScriptStorageError::Allocation(name))?;
    if !out.is_empty() || out.capacity() != count {
        return Err(PortableScriptStorageError::Capacity(name));
    }
    Ok(out)
}
pub(crate) fn text(source: &str) -> Result<String, PortableScriptStorageError> {
    text_with(source, |out, n| out.try_reserve_exact(n))
}
fn text_with(
    source: &str,
    allocate: impl FnOnce(&mut String, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<String, PortableScriptStorageError> {
    let _layout = bytes::<u8>(source.len())?;
    let mut out = String::new();
    allocate(&mut out, source.len())
        .map_err(|_| PortableScriptStorageError::Allocation("lexer text"))?;
    if !out.is_empty() || out.capacity() != source.len() {
        return Err(PortableScriptStorageError::Capacity("lexer text"));
    }
    out.push_str(source);
    Ok(out)
}
pub(crate) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), PortableScriptStorageError> {
    if out.len() == out.capacity() {
        return Err(PortableScriptStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
pub(crate) trait LexStorage {
    type Error;
    fn text(source: &str) -> Result<String, Self::Error>;
    fn token(out: &mut Vec<Token>, value: Token) -> Result<(), Self::Error>;
    fn diagnostic(
        out: &mut Vec<Diagnostic>,
        span: Span,
        message: &'static str,
    ) -> Result<(), Self::Error>;
}
pub(crate) struct Growing;
impl LexStorage for Growing {
    type Error = Infallible;
    fn text(source: &str) -> Result<String, Self::Error> {
        Ok(source.to_owned())
    }
    fn token(out: &mut Vec<Token>, value: Token) -> Result<(), Self::Error> {
        out.push(value);
        Ok(())
    }
    fn diagnostic(
        out: &mut Vec<Diagnostic>,
        span: Span,
        message: &'static str,
    ) -> Result<(), Self::Error> {
        out.push(Diagnostic::error(span, message));
        Ok(())
    }
}
pub(crate) struct Bounded;
impl LexStorage for Bounded {
    type Error = PortableScriptStorageError;
    fn text(source: &str) -> Result<String, Self::Error> {
        text(source)
    }
    fn token(out: &mut Vec<Token>, value: Token) -> Result<(), Self::Error> {
        push(out, value, "lexer tokens")
    }
    fn diagnostic(
        out: &mut Vec<Diagnostic>,
        span: Span,
        message: &'static str,
    ) -> Result<(), Self::Error> {
        if message.len() > MAX_LEX_MESSAGE_BYTES {
            return Err(PortableScriptStorageError::Capacity("lexer message length"));
        }
        if out.len() == out.capacity() {
            return Err(PortableScriptStorageError::Capacity("lexer diagnostics"));
        }
        push(
            out,
            Diagnostic::error(span, text(message)?),
            "lexer diagnostics",
        )
    }
}

#[cfg(test)]
mod tests;
