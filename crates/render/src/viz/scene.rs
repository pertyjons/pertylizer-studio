//! Renderer-agnostic 2D scene primitives and deterministic SVG export for headless testing.
mod svg;

use std::fmt::Write as _;

/// Normalized 2D viewport point in `[0.0, 1.0] × [0.0, 1.0]` (`(0, 0)` = top-left).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VizPoint {
    pub x: f32,
    pub y: f32,
}

impl VizPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Normalized 2D viewport rectangle in `[0.0, 1.0] × [0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VizRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl VizRect {
    pub const UNIT: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Text alignment hint for axis and marker labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[must_use]
pub enum LabelAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Semantic color/style token resolved by the host UI theme (never hardcoded pixel colors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub enum VizRole {
    GridMajor,
    GridMinor,
    AxisLabel,
    PrimaryTrace,
    SecondaryTrace,
    ReferenceTrace,
    DeltaTrace,
    PeakHold,
    FillPrimary,
    FillSecondary,
    MeterNominal,
    MeterWarning,
    MeterClip,
    MarkerPlayhead,
    MarkerLoop,
    MarkerTrigger,
    CorrelationPositive,
    CorrelationNegative,
}

/// One sample in a 2D scatter / goniometer point cloud with normalized brightness (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScatterSample {
    pub x: f32,
    pub y: f32,
    pub intensity: f32,
}

/// Renderer-agnostic 2D drawing command in normalized viewport coordinates.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum VizPrimitive {
    /// Axis or reference gridline segment.
    GridLine {
        start: VizPoint,
        end: VizPoint,
        role: VizRole,
    },
    /// Formatted axis tick or readout text.
    Label {
        at: VizPoint,
        text: String,
        role: VizRole,
        align: LabelAlign,
    },
    /// Open stroke polyline (waveform trace, spectrum curve, filter response, ADSR).
    Polyline {
        points: Vec<VizPoint>,
        role: VizRole,
        stroke_width: f32,
    },
    /// Filled polygon from `points` down to `baseline_y`.
    FilledCurve {
        points: Vec<VizPoint>,
        baseline_y: f32,
        role: VizRole,
    },
    /// Vertical min/max envelope band (zoomed-out waveforms and sample overviews).
    MinMaxBand {
        xs: Vec<f32>,
        y_top: Vec<f32>,
        y_bottom: Vec<f32>,
        role: VizRole,
    },
    /// 2D point cloud (vectorscope / goniometer Lissajous trail).
    ScatterCloud {
        points: Vec<ScatterSample>,
        role: VizRole,
    },
    /// 2D normalized `[0.0, 1.0]` intensity image (`height` rows × `width` columns, row-major
    /// from top = high frequency to bottom = low frequency) with monotonic revision for
    /// incremental GPU texture updates.
    Heatmap2D {
        rect: VizRect,
        width: usize,
        height: usize,
        revision: u64,
        values: Vec<f32>,
    },
    /// Vertical or horizontal audio level meter bar with optional RMS and peak-hold markers.
    MeterBar {
        rect: VizRect,
        vertical: bool,
        fill_norm: f32,
        rms_norm: Option<f32>,
        peak_hold_norm: Option<f32>,
        clipped: bool,
        role: VizRole,
    },
    /// Highlighted vertical or horizontal reference line (trigger level, playhead, 0 dB).
    MarkerLine {
        horizontal: bool,
        pos: f32,
        label: Option<String>,
        role: VizRole,
    },
    /// Shaded vertical or horizontal range band (loop region, clip range).
    RangeBand {
        horizontal: bool,
        start: f32,
        end: f32,
        role: VizRole,
    },
}

/// Complete reusable 2D visualization scene emitted by a builder and consumed by any renderer.
#[derive(Debug, Clone, Default, PartialEq)]
#[must_use]
pub struct VizScene {
    pub title: String,
    pub primitives: Vec<VizPrimitive>,
}

impl VizScene {
    /// Create an empty scene.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            primitives: Vec::new(),
        }
    }

    /// Clear primitives while keeping vector allocation capacity for next-frame reuse.
    pub fn clear(&mut self) {
        self.primitives.clear();
    }

    /// Push a drawing primitive onto the scene.
    pub fn push(&mut self, primitive: VizPrimitive) {
        self.primitives.push(primitive);
    }
}
