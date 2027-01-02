//! Shared presentation and playback metadata for native, static V2 node fields.
//! Travel is expressed in display units. The typed node decoder validates native values.
use serde::Serialize;
mod choices;
mod display;
mod format;
pub mod grid;
pub use choices::ChoiceOption;
pub use display::{DisplayValueError, parse_percent};
pub use format::display_percent;

/// Native numeric limits in serialized units, prior to route-specific preparation.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct NativeRange {
    pub minimum: f64,
    pub maximum: f64,
    pub minimum_inclusive: bool,
    pub maximum_inclusive: bool,
}

impl NativeRange {
    pub(super) const fn new(
        minimum: f64,
        maximum: f64,
        minimum_inclusive: bool,
        maximum_inclusive: bool,
    ) -> Self {
        Self {
            minimum,
            maximum,
            minimum_inclusive,
            maximum_inclusive,
        }
    }
}

/// Native catalogue completion stage (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`)
/// scheduled to make a declared-inert field play.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum CatalogueStage {
    #[serde(rename = "Stage 2")]
    Stage2,
    #[serde(rename = "Stage 3")]
    Stage3,
    #[serde(rename = "Stage 4")]
    Stage4,
    #[serde(rename = "Stage 5")]
    Stage5,
    #[serde(rename = "Stage 6")]
    Stage6,
    #[serde(rename = "Stage 7")]
    Stage7,
    #[serde(rename = "Stage 8")]
    Stage8,
    #[serde(rename = "Stage 9")]
    Stage9,
    #[serde(rename = "Stage 10")]
    Stage10,
    #[serde(rename = "Stage 11")]
    Stage11,
}

impl CatalogueStage {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stage2 => "Stage 2",
            Self::Stage3 => "Stage 3",
            Self::Stage4 => "Stage 4",
            Self::Stage5 => "Stage 5",
            Self::Stage6 => "Stage 6",
            Self::Stage7 => "Stage 7",
            Self::Stage8 => "Stage 8",
            Self::Stage9 => "Stage 9",
            Self::Stage10 => "Stage 10",
            Self::Stage11 => "Stage 11",
        }
    }
}

/// How a registered field relates to rendered audio in the owned-patch path.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlaybackClass {
    /// Audio-affecting value or choice field: changing from its register
    /// default (in a mode that uses it) to another accepted registered value
    /// changes rendered audio.
    Played,
    /// Audio-affecting reference field: switching between two valid referents
    /// changes rendered audio.
    Reference,
    /// Audio-affecting field whose alternatives are all refused by the
    /// owned-patch compiler (either the node kind is unavailable or only the
    /// single default value is accepted).
    Refused,
    /// Audio-affecting field accepted by the compiler that reaches no audio
    /// arithmetic yet; `stage` names the catalogue-completion stage that
    /// makes it play.
    DeclaredInert { stage: CatalogueStage },
    /// Not audio-affecting by contract (ADR-0027 / SOUND-INV-022 observation
    /// setting); classified here and not probed until an observation path exists.
    Observation,
}

impl PlaybackClass {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Played => "Played (audio-affecting)",
            Self::Reference => "Reference (audio-affecting)",
            Self::Refused => "Refused (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage2,
            } => "Declared inert until Stage 2 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage3,
            } => "Declared inert until Stage 3 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage4,
            } => "Declared inert until Stage 4 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage5,
            } => "Declared inert until Stage 5 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage6,
            } => "Declared inert until Stage 6 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage7,
            } => "Declared inert until Stage 7 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage8,
            } => "Declared inert until Stage 8 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage9,
            } => "Declared inert until Stage 9 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage10,
            } => "Declared inert until Stage 10 (audio-affecting)",
            Self::DeclaredInert {
                stage: CatalogueStage::Stage11,
            } => "Declared inert until Stage 11 (audio-affecting)",
            Self::Observation => "Observation (not audio-affecting)",
        }
    }
}

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ParameterDomain {
    pub variant: &'static str,
    /// Where a node keeps it. A `*` is the position of an entry in a list, from 0.
    pub path: &'static str,
    /// What lanes, routes and scripts call it. A `*` is the number of an entry, from 1.
    #[serde(skip)]
    pub key: &'static str,
    pub authored_type: &'static str,
    pub authored_domain: &'static str,
    /// Native tokens refused in the 44.1 kHz reference graph sweep.
    pub probe_refusals: Option<&'static [&'static str]>,
    pub native_bounds: Option<NativeRange>,
    pub native_unit: &'static str,
    pub display_unit: &'static str,
    pub scale: &'static str,
    pub minimum_reason: &'static str,
    pub maximum_reason: &'static str,
    pub core_check: &'static str,
    pub adapter_check: &'static str,
    pub playback_class: PlaybackClass,
    pub playback_route: &'static str,
    pub step_or_precision: &'static str,
    pub effective_behavior: &'static str,
    #[serde(serialize_with = "serialize_bound")]
    pub minimum: Option<f64>,
    #[serde(serialize_with = "serialize_bound")]
    pub maximum: Option<f64>,
    pub upper_exclusive: bool,
    display_units_per_native_unit: f64,
    /// Native JSON tokens a new node starts with: one for each entry of a list, or one for
    /// them all where their number can change. A required reference has none.
    #[serde(skip)]
    defaults: &'static [&'static str],
}

/// Serialize whole travel bounds without `.0` while preserving fractional bounds.
fn serialize_bound<S: serde::Serializer>(
    value: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    const EXACT_INT_MAX: f64 = 9_007_199_254_740_992.0; // 2^53
    match *value {
        Some(v) if !v.is_finite() => {
            Err(serde::ser::Error::custom("parameter bound must be finite"))
        }
        Some(v) if v.fract() == 0.0 && v.abs() <= EXACT_INT_MAX =>
        {
            #[allow(clippy::cast_possible_truncation)]
            serializer.serialize_i64(v as i64)
        }
        Some(v) => serializer.serialize_f64(v),
        None => serializer.serialize_none(),
    }
}

/// How the values lie along the travel of a dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialCurve {
    Linear,
    Logarithmic,
    Quadratic,
}

/// The number that stands for the `*` of `pattern` in `text`.
fn number_in(pattern: &str, text: &str) -> Option<usize> {
    let (before, after) = pattern.split_once('*')?;
    let digits = text.strip_prefix(before)?.strip_suffix(after)?;
    let number: usize = digits.parse().ok()?;
    (number.to_string() == digits).then_some(number)
}

impl ParameterDomain {
    /// Whether this is one setting in each entry of a list.
    #[must_use]
    pub fn in_list(&self) -> bool {
        self.path.contains('*')
    }

    /// The path in the entry at `position`, which only matters in a list.
    #[must_use]
    pub fn path_at(&self, position: usize) -> String {
        self.path.replace('*', &position.to_string())
    }

    /// The key in the entry at `position`.
    #[must_use]
    pub fn key_at(&self, position: usize) -> String {
        self.key.replace('*', &(position + 1).to_string())
    }

    /// How many entries a new node has, which is one for a setting that is not in a list.
    #[must_use]
    pub fn entries(&self) -> usize {
        self.defaults.len().max(1)
    }

    /// Native JSON token that the entry at `position` starts with.
    #[must_use]
    pub fn default_at(&self, position: usize) -> Option<&'static str> {
        self.defaults
            .get(position)
            .or(self.defaults.last())
            .copied()
    }

    #[must_use]
    pub fn curve(&self) -> DialCurve {
        match self.scale {
            "logarithmic" => DialCurve::Logarithmic,
            "exponential" | "squared" | "quadratic (Studio)" => DialCurve::Quadratic,
            _ => DialCurve::Linear,
        }
    }

    pub fn to_native(&self, display: f64) -> f64 {
        display / self.display_units_per_native_unit
    }

    /// Renderer constraints for presentation independently of authoring validation.
    pub fn playback_note(&self) -> String {
        [
            ("Classification", self.playback_class.label()),
            ("Playback route", self.playback_route),
            ("Core", self.core_check),
            ("Owned patch", self.adapter_check),
            ("Playback", self.effective_behavior),
        ]
        .into_iter()
        .filter(|(_, note)| !note.is_empty())
        .map(|(label, note)| format!("{label}: {note}"))
        .collect::<Vec<_>>()
        .join("\n")
    }

    pub fn is_integer(&self) -> bool {
        matches!(
            self.authored_type,
            "ChoirVoices"
                | "ChorusVoiceCount"
                | "ClockDivideFactor"
                | "ClockDividePhase"
                | "EnsembleVoices"
                | "EuclideanPulses"
                | "EuclideanRotation"
                | "EuclideanSteps"
                | "GateSeed"
                | "KeyboardCenter"
                | "ModalModes"
                | "ModalNote"
                | "MsegActiveCount"
                | "MsegSegmentSlot"
                | "Octaves"
                | "SidFrequencyMask"
                | "SidFrequencyRegister"
                | "SidPulseWidthRegister"
                | "SidSeed"
                | "SidSequenceLength"
                | "SidSequenceRate"
                | "SidWaveformMask"
                | "TuringLength"
                | "UnisonVoiceCount"
                | "VocoderOrder"
        )
    }
}

macro_rules! domain {
    ($variant:expr, $path:expr, $key:expr, $ty:expr, $domain:expr, $unit:expr, $scale:expr,
     $low_reason:expr, $high_reason:expr, $core:expr, $adapter:expr, $route:expr, $behavior:expr, $precision:expr, $min:expr,
     $max:expr, $native_bounds:expr, $refusals:expr, $native_unit:expr, $factor:expr, $exclusive:expr, $default:expr, $class:expr) => {
        ParameterDomain {
            variant: $variant,
            path: $path,
            key: $key,
            authored_type: $ty,
            authored_domain: $domain,
            native_bounds: $native_bounds,
            probe_refusals: $refusals,
            native_unit: $native_unit,
            display_unit: $unit,
            scale: $scale,
            minimum_reason: $low_reason,
            maximum_reason: $high_reason,
            core_check: $core,
            adapter_check: $adapter,
            playback_class: $class,
            playback_route: $route,
            effective_behavior: $behavior,
            step_or_precision: $precision,
            minimum: $min,
            maximum: $max,
            display_units_per_native_unit: $factor,
            upper_exclusive: $exclusive,
            defaults: $default,
        }
    };
}
pub static REGISTER: &[ParameterDomain] = include!("parameter_domains/register.rs");

pub fn fields(variant: &str) -> impl Iterator<Item = &'static ParameterDomain> + '_ {
    REGISTER
        .iter()
        .filter(move |field| field.variant == variant)
}

pub fn field(variant: &str, path: &str) -> Option<&'static ParameterDomain> {
    Some(at(variant, path)?.0)
}

/// The setting at a path, and the position of its entry where it is in a list.
#[must_use]
pub fn at(variant: &str, path: &str) -> Option<(&'static ParameterDomain, usize)> {
    fields(variant).find_map(|field| {
        if field.path == path && !field.in_list() {
            return Some((field, 0));
        }
        Some((field, number_in(field.path, path)?))
    })
}

/// The setting that a lane, a route or a script calls `key`, and the position of its entry.
#[must_use]
pub fn named(variant: &str, key: &str) -> Option<(&'static ParameterDomain, usize)> {
    fields(variant).find_map(|field| {
        if field.key == key && !field.in_list() {
            return Some((field, 0));
        }
        Some((field, number_in(field.key, key)?.checked_sub(1)?))
    })
}
