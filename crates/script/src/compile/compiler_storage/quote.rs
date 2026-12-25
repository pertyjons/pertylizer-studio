//! Quote compiler storage before allocating it.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CompilerStorageEntries(pub(super) usize);
impl CompilerStorageEntries {
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) struct CompilerMessageBytes(pub(super) usize);
impl CompilerMessageBytes {
    pub(super) fn new(value: usize) -> Result<Self, PortableScriptStorageError> {
        let _layout = bytes::<u8>(value)?;
        Ok(Self(value))
    }
    pub(super) const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PortableCompileStorageQuote {
    pub(super) capacities: [CompilerStorageEntries; 10],
    pub(super) source_bytes: ScriptSourceBytes,
    pub(super) messages: CompilerMessageBytes,
    pub(super) message_max: CompilerMessageBytes,
    construction: ScriptStorageBytes,
    program: ScriptStorageBytes,
    diagnostics: ScriptStorageBytes,
}
impl PortableCompileStorageQuote {
    pub fn for_source(source: &str) -> Result<Self, PortableScriptStorageError> {
        let preflight = bytes::<Diagnostic>(1)?.add(bytes::<u8>(128)?)?;
        if source.len() > MAX_SOURCE_LEN {
            let mut capacities = [CompilerStorageEntries(0); 10];
            capacities[Table::Diagnostics.index()] = CompilerStorageEntries(1);
            return Ok(Self {
                capacities,
                source_bytes: PortableLexStorageQuote::for_source("")?.source_bytes(),
                messages: CompilerMessageBytes::new(128)?,
                message_max: CompilerMessageBytes::new(128)?,
                construction: preflight,
                program: bytes::<u8>(0)?,
                diagnostics: preflight,
            });
        }
        let parser = PortableParserStorageQuote::for_source(source)?;
        let n = source
            .len()
            .checked_add(1)
            .ok_or(PortableScriptStorageError::Layout)?;
        let mul = |k| n.checked_mul(k).ok_or(PortableScriptStorageError::Layout);
        let added_diags = mul(32)?
            .checked_add(128)
            .ok_or(PortableScriptStorageError::Layout)?;
        let diags = parser
            .diagnostic_slots()
            .get()
            .checked_add(added_diags)
            .ok_or(PortableScriptStorageError::Layout)?;
        let message_max = source
            .len()
            .checked_mul(2)
            .and_then(|x| x.checked_add(256))
            .ok_or(PortableScriptStorageError::Layout)?;
        let messages = parser
            .diagnostic_slots()
            .get()
            .checked_mul(MAX_PARSER_MESSAGE_BYTES)
            .and_then(|x| added_diags.checked_mul(256).and_then(|y| x.checked_add(y)))
            .and_then(|x| source.len().checked_mul(4).and_then(|y| x.checked_add(y)))
            .ok_or(PortableScriptStorageError::Layout)?;
        let count = mul(128)?;
        let capacities = [
            count,
            count,
            count,
            count,
            0,
            source.matches("arr").count(),
            source.matches("state").count(),
            0,
            source.bytes().filter(|b| *b == b'=').count(),
            diags,
        ]
        .map(CompilerStorageEntries);
        let arrays = bytes::<Op>(count)?
            .add(bytes::<RegOp>(count)?)?
            .add(bytes::<f32>(count)?)?
            .add(bytes::<SourceInput>(count)?)?
            .add(bytes::<Diagnostic>(diags)?)?;
        let compiler = arrays
            .add(arrays)?
            .add(bytes::<BindingEntry>(0)?)?
            .add(bytes::<ArrayEntry>(
                capacities[Table::Arrays.index()].get(),
            )?)?
            .add(bytes::<StateEntry>(
                capacities[Table::States.index()].get(),
            )?)?
            .add(bytes::<ScriptParamDecl>(0)?)?
            .add(bytes::<String>(capacities[Table::Locals.index()].get())?)?
            .add(bytes::<u8>(source.len())?)?
            .add(bytes::<u8>(messages)?)?;
        let program = bytes::<RegOp>(MAX_INSTRUCTIONS)?
            .add(bytes::<f32>(MAX_INSTRUCTIONS + MAX_ARRAY_STORAGE)?)?
            .add(bytes::<SourceInput>(MAX_SOURCES)?)?;
        let diagnostics = bytes::<Diagnostic>(diags)?.add(bytes::<u8>(messages)?)?;
        Ok(Self {
            capacities,
            source_bytes: parser.lexer().source_bytes(),
            messages: CompilerMessageBytes::new(messages)?,
            message_max: CompilerMessageBytes::new(message_max)?,
            construction: parser
                .construction_backing_bound()
                .add(compiler)?
                .add(preflight)?,
            program,
            diagnostics,
        })
    }
    pub const fn construction_backing_bound(self) -> ScriptStorageBytes {
        self.construction
    }
    pub const fn program_backing_bound(self) -> ScriptStorageBytes {
        self.program
    }
    /// Maximum output diagnostics, including the single oversized-source preflight.
    pub const fn diagnostic_slots(self) -> CompilerStorageEntries {
        self.capacities[Table::Diagnostics.index()]
    }
    pub const fn diagnostic_backing_bound(self) -> ScriptStorageBytes {
        self.diagnostics
    }
}
