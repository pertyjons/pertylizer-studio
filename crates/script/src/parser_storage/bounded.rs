//! Bounded parser storage.
use super::*;

pub(crate) struct Bounded {
    pub(super) quote: PortableParserStorageQuote,
    failure: Option<PortableScriptStorageError>,
    children: usize,
    lists: usize,
    pub(super) copied: usize,
    #[cfg(test)]
    fault_after: Option<usize>,
    #[cfg(test)]
    attempts: usize,
}
impl Bounded {
    pub(crate) fn new(
        quote: PortableParserStorageQuote,
        diags: Vec<Diagnostic>,
    ) -> Result<(Self, Vec<Diagnostic>), PortableScriptStorageError> {
        let mut output = reserve(quote.diagnostics.get(), "parser diagnostics")?;
        for diag in diags {
            push(&mut output, diag, "parser diagnostics")?;
        }
        Ok((
            Self {
                quote,
                failure: None,
                children: 0,
                lists: 0,
                copied: 0,
                #[cfg(test)]
                fault_after: None,
                #[cfg(test)]
                attempts: 0,
            },
            output,
        ))
    }
    fn before_allocation(&mut self) -> bool {
        #[cfg(test)]
        {
            if self.failed() {
                return false;
            }
            self.attempts += 1;
            if let Some(left) = self.fault_after.as_mut() {
                if *left == 0 {
                    self.failure = Some(PortableScriptStorageError::Allocation(
                        "injected parser allocation",
                    ));
                    return false;
                }
                *left -= 1;
            }
        }
        !self.failed()
    }
    #[cfg(test)]
    pub(crate) fn fail_after(&mut self, count: usize) {
        self.fault_after = Some(count);
        self.attempts = 0;
    }
    #[cfg(test)]
    pub(crate) fn allocation_attempts(&self) -> usize {
        self.attempts
    }
    fn accept<T>(&mut self, result: Result<T, PortableScriptStorageError>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                if self.failure.is_none() {
                    self.failure = Some(error);
                }
                None
            }
        }
    }
    fn debit(
        &mut self,
        amount: usize,
        used: usize,
        limit: usize,
        name: &'static str,
    ) -> Option<usize> {
        self.accept(
            used.checked_add(amount)
                .filter(|next| *next <= limit)
                .ok_or(PortableScriptStorageError::Capacity(name)),
        )
    }
}
impl ParserStorage for Bounded {
    type Error = PortableScriptStorageError;
    fn root<T>(&mut self, kind: Root) -> Vec<T> {
        if self.failed() {
            return Vec::new();
        }
        let count = self.quote.roots[kind.index()].get();
        if count > 0 && !self.before_allocation() {
            return Vec::new();
        }
        self.accept(reserve(count, "parser roots"))
            .unwrap_or_default()
    }
    fn push_root<T>(&mut self, out: &mut Vec<T>, value: T) {
        if self.failed() {
            return;
        }
        self.accept(push(out, value, "parser roots"));
    }
    fn push_list(&mut self, out: &mut Vec<Expr>, value: Expr) {
        if self.failed() {
            return;
        }
        let Some(next) = self.debit(
            1,
            self.lists,
            self.quote.lists.get(),
            "parser list aggregate",
        ) else {
            return;
        };
        if out.len() == out.capacity() {
            let target = if out.capacity() == 0 {
                Some(1)
            } else {
                out.capacity().checked_mul(2)
            };
            let Some(target) = self.accept(target.ok_or(PortableScriptStorageError::Layout)) else {
                return;
            };
            if !self.before_allocation() {
                return;
            }
            if self.accept(grow_list(out, target)).is_none() {
                return;
            }
        }
        if self.accept(push(out, value, "parser list")).is_some() {
            self.lists = next;
        }
    }
    fn text(&mut self, source: &str) -> String {
        if self.failed() {
            return String::new();
        }
        let Some(next) = self.debit(
            source.len(),
            self.copied,
            self.quote.lexer.source_bytes().get(),
            "parser copied text",
        ) else {
            return String::new();
        };
        if !source.is_empty() && !self.before_allocation() {
            return String::new();
        }
        match self.accept(text(source)) {
            Some(value) => {
                self.copied = next;
                value
            }
            None => String::new(),
        }
    }
    fn child(&mut self, value: Expr) -> ExprChild {
        if self.failed() {
            return ExprChild::failed();
        }
        let Some(next) = self.debit(
            1,
            self.children,
            self.quote.children.get(),
            "parser child aggregate",
        ) else {
            return ExprChild::failed();
        };
        if !self.before_allocation() {
            return ExprChild::failed();
        }
        match self.accept(ExprChild::try_new(value)) {
            Some(child) => {
                self.children = next;
                child
            }
            None => ExprChild::failed(),
        }
    }
    fn diagnostic(&mut self, out: &mut Vec<Diagnostic>, span: Span, message: &'static str) {
        if self.failed() {
            return;
        }
        if message.len() > MAX_PARSER_MESSAGE_BYTES {
            self.accept::<()>(Err(PortableScriptStorageError::Capacity(
                "parser message length",
            )));
            return;
        }
        if out.len() == out.capacity() {
            self.accept::<()>(Err(PortableScriptStorageError::Capacity(
                "parser diagnostics",
            )));
            return;
        }
        if !self.before_allocation() {
            return;
        }
        let Some(message) = self.accept(text(message)) else {
            return;
        };
        self.accept(push(
            out,
            Diagnostic::error(span, message),
            "parser diagnostics",
        ));
    }
    fn compact(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
        if self.failed() {
            return Vec::new();
        }
        if !diags.is_empty() && !self.before_allocation() {
            return Vec::new();
        }
        let Some(mut output) = self.accept(reserve(diags.len(), "parser diagnostic output")) else {
            return Vec::new();
        };
        for diag in diags {
            if self
                .accept(push(&mut output, diag, "parser diagnostic output"))
                .is_none()
            {
                return Vec::new();
            }
        }
        output
    }
    fn failed(&self) -> bool {
        self.failure.is_some()
    }
    fn finish(self) -> Result<(), Self::Error> {
        match self.failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
fn grow_list(out: &mut Vec<Expr>, target: usize) -> Result<(), PortableScriptStorageError> {
    grow_list_with(out, target, |out, additional| {
        out.try_reserve_exact(additional)
    })
}
pub(super) fn grow_list_with(
    out: &mut Vec<Expr>,
    target: usize,
    allocate: impl FnOnce(&mut Vec<Expr>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<(), PortableScriptStorageError> {
    let _layout = bytes::<Expr>(target)?;
    let additional = target
        .checked_sub(out.len())
        .ok_or(PortableScriptStorageError::Layout)?;
    allocate(out, additional).map_err(|_| PortableScriptStorageError::Allocation("parser list"))?;
    if out.capacity() != target {
        return Err(PortableScriptStorageError::Capacity("parser list grant"));
    }
    Ok(())
}
