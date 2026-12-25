//! Portable parser construction. Compiler/program/cache ownership is separate.
use crate::{
    ast::*,
    diag::Diagnostic,
    portable_storage::{
        PortableLexStorageQuote, PortableScriptStorageError, ScriptStorageBytes, bytes, push,
        reserve, text,
    },
    span::Span,
};
use std::convert::Infallible;

mod bounded;
pub(super) use bounded::*;
mod quote;
pub use quote::*;
#[derive(Clone, Copy)]
pub(crate) enum Root {
    Bindings,
    Arrays,
    States,
    Params,
    Delays,
    Body,
    Outputs,
}
impl Root {
    fn index(self) -> usize {
        match self {
            Self::Bindings => 0,
            Self::Arrays => 1,
            Self::States => 2,
            Self::Params => 3,
            Self::Delays => 4,
            Self::Body => 5,
            Self::Outputs => 6,
        }
    }
}
pub(crate) trait ParserStorage {
    type Error;
    fn root<T>(&mut self, kind: Root) -> Vec<T>;
    fn push_root<T>(&mut self, out: &mut Vec<T>, value: T);
    fn push_list(&mut self, out: &mut Vec<Expr>, value: Expr);
    fn text(&mut self, source: &str) -> String;
    fn child(&mut self, value: Expr) -> ExprChild;
    fn diagnostic(&mut self, out: &mut Vec<Diagnostic>, span: Span, message: &'static str);
    fn compact(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic>;
    fn failed(&self) -> bool;
    fn finish(self) -> Result<(), Self::Error>;
}
pub(crate) struct Host;
impl ParserStorage for Host {
    type Error = Infallible;
    fn root<T>(&mut self, _: Root) -> Vec<T> {
        Vec::new()
    }
    fn push_root<T>(&mut self, out: &mut Vec<T>, value: T) {
        out.push(value);
    }
    fn push_list(&mut self, out: &mut Vec<Expr>, value: Expr) {
        out.push(value);
    }
    fn text(&mut self, source: &str) -> String {
        source.to_owned()
    }
    fn child(&mut self, value: Expr) -> ExprChild {
        ExprChild::new(value)
    }
    fn diagnostic(&mut self, out: &mut Vec<Diagnostic>, span: Span, message: &'static str) {
        out.push(Diagnostic::error(span, message));
    }
    fn compact(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
        diags
    }
    fn failed(&self) -> bool {
        false
    }
    fn finish(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
