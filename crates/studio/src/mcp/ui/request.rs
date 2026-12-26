//! Closed argument objects of the UI tools.
use schemars::JsonSchema;
use serde::Deserialize;

/// The most steps in one input request.
pub(super) const STEPS: usize = 64;
/// The most characters in one text step.
pub(super) const TEXT: usize = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Detail {
    /// Role, name, value, state and bounds.
    #[default]
    Summary,
    /// Also rows, help and the state a control reports, such as Tracker cells.
    Full,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Inspect {
    /// Search only inside this target.
    pub within: Option<String>,
    /// The control's own key, such as `note-editor`.
    pub key: Option<String>,
    /// Role in snake case, such as `button`, `text_input` or `dialog`.
    pub role: Option<String>,
    /// Text contained in the accessible name, ignoring case.
    pub name: Option<String>,
    #[serde(default)]
    pub detail: Detail,
    /// Include hidden controls and parts of the layout.
    #[serde(default)]
    pub all: bool,
    /// Skip this many matches. Pass `next_offset` from the preceding reply,
    /// together with its `revision`.
    #[serde(default)]
    pub offset: usize,
    /// Refuse if the document has another revision than this.
    pub revision: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Activity {
    /// Omit or pass zero for a fresh snapshot. Continue with next_offset.
    #[serde(default)]
    pub offset: usize,
}

/// Logical pixels from the target's top left corner.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct At {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Button {
    #[default]
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Press {
    /// Press and release.
    #[default]
    Tap,
    /// Press and keep holding, for at most 60 seconds.
    Down,
    /// The automatic repeat of a held key.
    Repeat,
    Up,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub(super) struct Mods {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// One step. Omitted positions mean the middle of the target's visible part.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Step {
    Move {
        at: Option<At>,
    },
    Click {
        at: Option<At>,
        #[serde(default)]
        button: Button,
    },
    /// Press at one position, move in four steps and release at another.
    Drag {
        from: Option<At>,
        to: At,
    },
    /// Positive `dy` scrolls towards the end.
    Scroll {
        at: Option<At>,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
    },
    /// A key by its position on a US keyboard, such as `KeyZ`, `Minus` or
    /// `ArrowDown`. For another layout give the character it types.
    Key {
        code: String,
        #[serde(default)]
        press: Press,
        /// The character without modifiers. Defaults to the US layout.
        base: Option<char>,
        /// The character with the held modifiers.
        logical: Option<char>,
        /// Held around a tap.
        #[serde(default)]
        with: Mods,
    },
    /// Type into the focused text field.
    Text {
        text: String,
    },
    /// Take keyboard focus away as switching to another window does.
    Blur {},
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    /// A `target` from the latest ui_inspect. Keys and text need it focused.
    pub target: String,
    /// The `revision` from the latest reply.
    pub revision: String,
    /// 1 to 64 steps, run in order.
    pub steps: Vec<Step>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Capture {
    /// The control to show. Omit it for the main window.
    pub target: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    /// Also list advisories, such as targets smaller than 12 pixels.
    #[serde(default)]
    pub advisories: bool,
}

/// Takes no arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Playback {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Measure {
    /// Steps in the level curve, from 1 to 200. The default is 100.
    pub steps: Option<usize>,
    /// Also compare with capture A, which Pin A in Analyze keeps.
    #[serde(default)]
    pub compare: bool,
    /// Also save the audio as a stereo 32-bit float WAV and return its path.
    #[serde(default)]
    pub save: bool,
}
