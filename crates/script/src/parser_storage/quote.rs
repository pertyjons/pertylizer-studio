//! Quote parser storage before allocating it.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ParserStorageEntries(pub(super) usize);
impl ParserStorageEntries {
    pub const fn get(self) -> usize {
        self.0
    }
}
pub(crate) const MAX_PARSER_MESSAGE_BYTES: usize =
    "expected `left`, `right`, `pitch`, `vel`, `dur`, or `gate` after `out.`".len();
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PortableParserStorageQuote {
    pub(super) lexer: PortableLexStorageQuote,
    pub(super) roots: [ParserStorageEntries; 7],
    pub(super) children: ParserStorageEntries,
    pub(super) lists: ParserStorageEntries,
    pub(super) diagnostics: ParserStorageEntries,
    parser: ScriptStorageBytes,
    peak: ScriptStorageBytes,
}
impl PortableParserStorageQuote {
    pub fn for_source(source: &str) -> Result<Self, PortableScriptStorageError> {
        let lexer = PortableLexStorageQuote::for_source(source)?;
        let n = source
            .len()
            .checked_add(1)
            .ok_or(PortableScriptStorageError::Layout)?;
        let mul = |factor| {
            n.checked_mul(factor)
                .ok_or(PortableScriptStorageError::Layout)
        };
        let children = mul(3)?;
        let lists = mul(2)?;
        let diagnostics = mul(16)?
            .checked_add(128)
            .ok_or(PortableScriptStorageError::Layout)?;
        let roots = [
            source.matches("src").count(),
            source.matches("arr").count(),
            source.matches("state").count(),
            source.matches("param").count(),
            source.matches("delay").count(),
            source.bytes().filter(|b| *b == b'=').count() + source.matches("delay_write").count(),
            source.matches("out").count(),
        ]
        .map(ParserStorageEntries);
        let parser = bytes::<Binding>(roots[0].get())?
            .add(bytes::<ArrayDecl>(roots[1].get())?)?
            .add(bytes::<StateDecl>(roots[2].get())?)?
            .add(bytes::<ParamDecl>(roots[3].get())?)?
            .add(bytes::<DelayDecl>(roots[4].get())?)?
            .add(bytes::<BodyStmt>(roots[5].get())?)?
            .add(bytes::<Output>(roots[6].get())?)?
            .add(bytes::<Expr>(children)?)?
            .add(bytes::<Expr>(mul(8)?)?)?
            .add(bytes::<u8>(source.len())?)?
            .add(bytes::<Diagnostic>(
                diagnostics
                    .checked_mul(2)
                    .ok_or(PortableScriptStorageError::Layout)?,
            )?)?
            .add(bytes::<u8>(
                diagnostics
                    .checked_mul(MAX_PARSER_MESSAGE_BYTES)
                    .ok_or(PortableScriptStorageError::Layout)?,
            )?)?;
        Ok(Self {
            lexer,
            roots,
            children: ParserStorageEntries(children),
            lists: ParserStorageEntries(lists),
            diagnostics: ParserStorageEntries(diagnostics),
            parser,
            peak: lexer.backing_bytes().add(parser)?,
        })
    }
    pub const fn lexer(self) -> PortableLexStorageQuote {
        self.lexer
    }
    pub const fn parser_backing_bound(self) -> ScriptStorageBytes {
        self.parser
    }
    pub const fn construction_backing_bound(self) -> ScriptStorageBytes {
        self.peak
    }
    pub const fn child_slots(self) -> ParserStorageEntries {
        self.children
    }
    pub const fn list_items(self) -> ParserStorageEntries {
        self.lists
    }
    pub const fn diagnostic_slots(self) -> ParserStorageEntries {
        self.diagnostics
    }
}
