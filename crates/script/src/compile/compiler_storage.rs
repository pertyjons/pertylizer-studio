//! Fallible native compiler owners; Host uses the same emission with growing storage.
use super::{ArrayEntry, BindingEntry, SourceInput, StateEntry};
use crate::bytecode::{
    MAX_ARRAY_STORAGE, MAX_INSTRUCTIONS, MAX_SOURCE_LEN, MAX_SOURCES, Op, RegOp,
};
use crate::unit::ScriptParamDecl;
use crate::{
    Diagnostic, PortableParserStorageQuote, PortableScriptStorageError, Severity, Span,
    parser_storage::MAX_PARSER_MESSAGE_BYTES,
    portable_storage::{
        PortableLexStorageQuote, ScriptSourceBytes, ScriptStorageBytes, bytes, push, reserve, text,
    },
};
use std::{
    convert::Infallible,
    fmt::{self, Write},
};

mod bounded;
pub(super) use bounded::*;
mod quote;
pub use quote::*;
mod text;
use text::*;

#[derive(Clone, Copy)]
pub(super) enum Table {
    Code,
    RegCode,
    Constants,
    Inputs,
    Bindings,
    Arrays,
    States,
    Params,
    Locals,
    Diagnostics,
}
impl Table {
    const fn index(self) -> usize {
        self as usize
    }
}
pub(super) trait Storage {
    type Error;
    fn root<T>(&mut self, table: Table) -> Vec<T>;
    fn push<T>(&mut self, out: &mut Vec<T>, value: T);
    fn text(&mut self, source: &str) -> String;
    fn diagnostic(
        &mut self,
        out: &mut Vec<Diagnostic>,
        span: Span,
        severity: Severity,
        message: impl fmt::Display,
    );
    fn migrate(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic>;
    fn compact<T>(&mut self, out: Vec<T>) -> Vec<T>;
    fn failed(&self) -> bool;
    fn finish(self) -> Result<(), Self::Error>;
}
pub(super) struct Host;
impl Storage for Host {
    type Error = Infallible;
    fn root<T>(&mut self, _: Table) -> Vec<T> {
        Vec::new()
    }
    fn push<T>(&mut self, out: &mut Vec<T>, value: T) {
        out.push(value);
    }
    fn text(&mut self, source: &str) -> String {
        source.to_owned()
    }
    fn diagnostic(
        &mut self,
        out: &mut Vec<Diagnostic>,
        span: Span,
        severity: Severity,
        message: impl fmt::Display,
    ) {
        out.push(Diagnostic {
            span,
            severity,
            message: message.to_string(),
        });
    }
    fn migrate(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
        diags
    }
    fn compact<T>(&mut self, out: Vec<T>) -> Vec<T> {
        out
    }
    fn failed(&self) -> bool {
        false
    }
    fn finish(self) -> Result<(), Self::Error> {
        Ok(())
    }
}
pub(super) fn preflight(
    message: impl fmt::Display,
) -> Result<Vec<Diagnostic>, PortableScriptStorageError> {
    let length = formatted_len(&message, 128)?;
    let mut out = reserve(1, "compiler preflight")?;
    let message = formatted(&message, length)?;
    push(
        &mut out,
        Diagnostic::error(Span::new(0, 0), message),
        "compiler preflight",
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests;
