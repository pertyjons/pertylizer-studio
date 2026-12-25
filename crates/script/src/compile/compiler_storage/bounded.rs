//! Bounded compiler storage.
use super::*;

pub(in super::super) struct Bounded {
    pub(super) quote: PortableCompileStorageQuote,
    failure: Option<PortableScriptStorageError>,
    copied: usize,
    messages: usize,
    #[cfg(test)]
    fault_after: Option<usize>,
    #[cfg(test)]
    attempts: usize,
}
impl Bounded {
    pub(in super::super) fn new(quote: PortableCompileStorageQuote) -> Self {
        Self {
            quote,
            failure: None,
            copied: 0,
            messages: 0,
            #[cfg(test)]
            fault_after: None,
            #[cfg(test)]
            attempts: 0,
        }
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
    fn allocation(&mut self) -> bool {
        #[cfg(test)]
        {
            if self.failed() {
                return false;
            }
            self.attempts += 1;
            if let Some(left) = self.fault_after.as_mut() {
                if *left == 0 {
                    self.failure = Some(PortableScriptStorageError::Allocation(
                        "injected compiler allocation",
                    ));
                    return false;
                }
                *left -= 1;
            }
        }
        !self.failed()
    }
    fn debit(
        &mut self,
        used: usize,
        added: usize,
        limit: usize,
        name: &'static str,
    ) -> Option<usize> {
        self.accept(
            used.checked_add(added)
                .filter(|x| *x <= limit)
                .ok_or(PortableScriptStorageError::Capacity(name)),
        )
    }
    #[cfg(test)]
    pub(in super::super) fn fail_after(&mut self, after: usize) {
        self.fault_after = Some(after);
        self.attempts = 0;
    }
    #[cfg(test)]
    pub(in super::super) fn attempts(&self) -> usize {
        self.attempts
    }
}
impl Storage for Bounded {
    type Error = PortableScriptStorageError;
    fn root<T>(&mut self, table: Table) -> Vec<T> {
        if self.failed() {
            return Vec::new();
        }
        let count = self.quote.capacities[table.index()].get();
        if count > 0 && !self.allocation() {
            return Vec::new();
        }
        self.accept(reserve(count, "compiler table"))
            .unwrap_or_default()
    }
    fn push<T>(&mut self, out: &mut Vec<T>, value: T) {
        if !self.failed() {
            self.accept(push(out, value, "compiler table"));
        }
    }
    fn text(&mut self, source: &str) -> String {
        if self.failed() {
            return String::new();
        }
        let Some(next) = self.debit(
            self.copied,
            source.len(),
            self.quote.source_bytes.get(),
            "compiler text",
        ) else {
            return String::new();
        };
        if !source.is_empty() && !self.allocation() {
            return String::new();
        }
        match self.accept(text(source)) {
            Some(out) => {
                self.copied = next;
                out
            }
            None => String::new(),
        }
    }
    fn diagnostic(
        &mut self,
        out: &mut Vec<Diagnostic>,
        span: Span,
        severity: Severity,
        message: impl fmt::Display,
    ) {
        if self.failed() {
            return;
        }
        if out.len() == out.capacity() {
            self.accept::<()>(Err(PortableScriptStorageError::Capacity(
                "compiler diagnostics",
            )));
            return;
        }
        let Some(length) = self.accept(formatted_len(&message, self.quote.message_max.get()))
        else {
            return;
        };
        let Some(next) = self.debit(
            self.messages,
            length,
            self.quote.messages.get(),
            "compiler messages",
        ) else {
            return;
        };
        if length > 0 && !self.allocation() {
            return;
        }
        let Some(message) = self.accept(formatted(&message, length)) else {
            return;
        };
        if self
            .accept(push(
                out,
                Diagnostic {
                    span,
                    severity,
                    message,
                },
                "compiler diagnostics",
            ))
            .is_some()
        {
            self.messages = next;
        }
    }
    fn migrate(&mut self, diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
        let mut out = self.root(Table::Diagnostics);
        for diag in diags {
            if self.failed() {
                break;
            }
            let Some(next) = self.debit(
                self.messages,
                diag.message.capacity(),
                self.quote.messages.get(),
                "compiler parser messages",
            ) else {
                break;
            };
            self.push(&mut out, diag);
            self.messages = next;
        }
        out
    }
    fn compact<T>(&mut self, out: Vec<T>) -> Vec<T> {
        if self.failed() {
            return Vec::new();
        }
        if !out.is_empty() && !self.allocation() {
            return Vec::new();
        }
        let Some(mut compact) = self.accept(reserve(out.len(), "compiler output")) else {
            return Vec::new();
        };
        for value in out {
            self.push(&mut compact, value);
        }
        compact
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
