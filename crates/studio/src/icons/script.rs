//! Glyphs for the suggestions in the Script editor, one for each kind of name.
use pert_ui::{IconGlyph, RuntimeError};
use perty_script::completion::Kind;

pub(crate) struct ScriptIcons {
    keyword: IconGlyph,
    output: IconGlyph,
    function: IconGlyph,
    constant: IconGlyph,
    input: IconGlyph,
    local: IconGlyph,
    parameter: IconGlyph,
    state: IconGlyph,
    array: IconGlyph,
    delay: IconGlyph,
    source: IconGlyph,
    address: IconGlyph,
}

impl ScriptIcons {
    pub(super) fn register(
        glyph: impl Fn(char) -> Result<IconGlyph, RuntimeError>,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            keyword: glyph('\u{E097}')?,
            // The arrow points out of the Script here and into it for an input.
            output: glyph('\u{E0BA}')?,
            function: glyph('\u{E001}')?,
            constant: glyph('\u{E09C}')?,
            input: glyph('\u{E0BB}')?,
            local: glyph('\u{E0E6}')?,
            parameter: glyph('\u{E044}')?,
            state: glyph('\u{E02B}')?,
            array: glyph('\u{E09A}')?,
            delay: glyph('\u{E033}')?,
            source: glyph('\u{E0B5}')?,
            address: glyph('\u{E134}')?,
        })
    }

    pub(crate) fn kind(&self, kind: Kind) -> IconGlyph {
        match kind {
            Kind::Keyword => &self.keyword,
            Kind::Output => &self.output,
            Kind::Function => &self.function,
            Kind::Constant => &self.constant,
            Kind::Input => &self.input,
            Kind::Local => &self.local,
            Kind::Parameter => &self.parameter,
            Kind::State => &self.state,
            Kind::Array => &self.array,
            Kind::Delay => &self.delay,
            Kind::Source => &self.source,
            Kind::Address => &self.address,
        }
        .clone()
    }
}
