//! Glyphs for the editor toolbars, named by what the control does.
use pert_ui::{IconGlyph, RuntimeError};

macro_rules! tools {
    ($($(#[$doc:meta])* $name:ident = $code:literal,)*) => {
        pub(crate) struct ToolIcons {
            $($(#[$doc])* pub(crate) $name: IconGlyph,)*
        }
        impl ToolIcons {
            pub(super) fn register(
                glyph: impl Fn(char) -> Result<IconGlyph, RuntimeError>,
            ) -> Result<Self, RuntimeError> {
                Ok(Self { $($name: glyph($code)?,)* })
            }
        }
    };
}

tools! {
    scroll_back = '\u{E05C}',
    scroll_forward = '\u{E05D}',
    follow_playhead = '\u{E129}',
    track_add = '\u{E17B}',
    track_remove = '\u{E17C}',
    pattern = '\u{E123}',
    pattern_next = '\u{E124}',
    clip_repeat = '\u{E182}',
    clip_length = '\u{E168}',
    transpose = '\u{E18A}',
    gain = '\u{E155}',
    note = '\u{E067}',
    overview = '\u{E09A}',
    polyphony = '\u{E142}',
    velocity = '\u{E06A}',
    ghosts = '\u{E150}',
    bar_length = '\u{E17D}',
    step_record = '\u{E0E9}',
    grid_new = '\u{E0BD}',
    gate = '\u{E01F}',
    zoom_fit = '\u{E09B}',
    cable_remove = '\u{E136}',
    live = '\u{E0E3}',
    live_off = '\u{E0E4}',
    freeze = '\u{E0F8}',
    compare = '\u{E10A}',
    automation = '\u{E06E}',
    span_start = '\u{E12C}',
    span_middle = '\u{E06F}',
    span_end = '\u{E12D}',
}
