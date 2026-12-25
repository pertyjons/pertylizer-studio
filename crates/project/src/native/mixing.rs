//! Panning, mixing and output.
use super::*;

definition!(KeyboardPannerDefinition {
    spread: UnitValue,
    center: KeyboardCenter,
    curve: BipolarAmount,
    invert: Polarity,
});
definition!(SpatialPannerDefinition {
    x: BipolarAmount,
    y: BipolarAmount,
    z: BipolarAmount,
    diffusion: UnitValue,
    er_level: UnitValue,
    direct_level: UnitValue,
    absorption: UnitValue,
    air_absorption: UnitValue,
    distance: UnitValue,
});
definition!(VectorMixerDefinition {
    x: BipolarAmount,
    y: BipolarAmount,
});
definition!(MidSideDefinition {
    width: UnitValue,
    mid_gain: MidSideGain,
    side_gain: MidSideGain,
    rotation: BipolarAmount,
    mix: UnitValue
});
definition!(MixerDefinition {
    // Fixed domain tuple: index N-1 is declared parameter input_N / port inN.
    // These are parameter roles, not allocated entities or presentation order.
    input_levels: [SignedAmplitude; 8],
    master: LinearGain,
    mute: bool,
    limiter_enabled: bool
});
definition!(StereoOutputDefinition {
    level: LinearGain,
    pan: Pan,
    mute: bool,
    limiter_enabled: bool,
    dither: bool
});
