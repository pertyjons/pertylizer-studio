//! Reproducible compiled-count, synthetic scaling, release throughput, and
//! bit-exact PCM baseline harness for Core V2 real-time arrangement playback.

use perty_core::DeviceSampleRate;
use perty_engine::{
    node::kernels::PreparedNode,
    plan::{CompiledPlan, PlanOp},
};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        AllocationAuthority,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    automation::SongTick,
    document::{InstrumentTrack, Track},
    graph::GraphDefinition,
    identity::{ChannelId, EdgeId, GraphId, InstrumentId, NodeId, PatchId, PlacementId, TrackId},
    timeline::{PatternPlacement, Placement},
};
use perty_render::owned_patch::jobs::{ArrangementPlayback, PreparedArrangementProgram};
use std::{collections::BTreeMap, fs, io::Cursor, path::PathBuf, time::Instant};

const BLOCK_FRAMES: usize = 240;
const BENCH_BLOCKS: usize = 40; // 40 * 240 = 9,600 frames = 200 ms at 48 kHz.

#[derive(Debug, Clone)]
struct PlanMetrics {
    voice_instances: u32,
    voice_group_grants: usize,
    total_ops: usize,
    node_ops: usize,
    modulate_ops: usize,
    capture_ops: usize,
    feedback_ops: usize,
    prepared_nodes: usize,
    instance_groups: usize,
    sum_groups: usize,
    parameter_rows: usize,
    parameter_addresses: usize,
    taps: usize,
    tap_addresses: usize,
    arena_samples: usize,
    buffer_count: usize,
    kernel_counts: BTreeMap<String, usize>,
}

fn kernel_label(node: &PreparedNode) -> String {
    let debug = format!("{node:?}");
    debug
        .split([' ', '{', '('])
        .next()
        .unwrap_or("Unknown")
        .to_owned()
}

impl PlanMetrics {
    fn from_plan(plan: &CompiledPlan) -> Self {
        let mut node_ops = 0_usize;
        let mut modulate_ops = 0_usize;
        let mut capture_ops = 0_usize;
        let mut feedback_ops = 0_usize;
        let mut kernel_counts: BTreeMap<String, usize> = BTreeMap::new();
        let prepared = plan.prepared_nodes();
        for op in plan.ops() {
            match op {
                PlanOp::Node(step) => {
                    node_ops += 1;
                    if let Some(record) = prepared.get(step.prepared().index()) {
                        *kernel_counts.entry(kernel_label(record)).or_insert(0) += 1;
                    }
                }
                PlanOp::Modulate(_) => modulate_ops += 1,
                PlanOp::CaptureModulation { .. } => capture_ops += 1,
                PlanOp::FeedbackWrite { .. } => feedback_ops += 1,
                PlanOp::Output { .. } => {}
            }
        }
        Self {
            voice_instances: plan.voice_instances().get(),
            voice_group_grants: plan.voice_group_grants().len(),
            total_ops: plan.ops().len(),
            node_ops,
            modulate_ops,
            capture_ops,
            feedback_ops,
            prepared_nodes: prepared.len(),
            instance_groups: plan.instance_groups().len(),
            sum_groups: plan.sum_groups().len(),
            parameter_rows: plan.parameter_targets().len(),
            parameter_addresses: plan.parameter_addresses().len(),
            taps: plan.taps().len(),
            tap_addresses: plan.tap_addresses().len(),
            arena_samples: plan.arena_samples(),
            buffer_count: plan.buffer_count(),
            kernel_counts,
        }
    }

    fn top_kernels(&self, limit: usize) -> String {
        let mut pairs: Vec<(&str, usize)> = self
            .kernel_counts
            .iter()
            .map(|(k, &v)| (k.as_str(), v))
            .collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        pairs
            .into_iter()
            .take(limit)
            .map(|(k, v)| format!("{k}:{v}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Bit-exact 128-bit FNV-1a digest of IEEE-754 f32 sample words.
fn pcm_digest(samples: &[f32]) -> (u128, f32) {
    const FNV_OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const FNV_PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash = FNV_OFFSET;
    let mut peak = 0.0_f32;
    for &sample in samples {
        assert!(
            sample.is_finite(),
            "non-finite sample encountered: {sample}"
        );
        peak = peak.max(sample.abs());
        for byte in sample.to_bits().to_le_bytes() {
            hash ^= u128::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    (hash, peak)
}

fn clone_graph_with_fresh_ids(
    graph: &GraphDefinition,
    batch: &mut perty_project::authoring::AllocationBatch,
) -> Result<GraphDefinition, Box<dyn std::error::Error>> {
    let mut cloned = graph.clone();
    cloned.id = batch.allocate::<GraphId>()?;
    let mut node_map: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    for node in &mut cloned.nodes {
        let fresh = batch.allocate::<NodeId>()?;
        node_map.insert(node.id, fresh);
        node.id = fresh;
    }
    for edge in &mut cloned.edges {
        edge.id = batch.allocate::<EdgeId>()?;
        edge.from.node = *node_map
            .get(&edge.from.node)
            .ok_or("edge source node missing from cloned graph")?;
        edge.to.node = *node_map
            .get(&edge.to.node)
            .ok_or("edge target node missing from cloned graph")?;
    }
    if let Some(output) = &mut cloned.output {
        output.node = *node_map
            .get(&output.node)
            .ok_or("graph output node missing from cloned graph")?;
    }
    Ok(cloned)
}

/// Build a controlled native project with `instrument_count` identical 8-voice instruments
/// cloned from `subtractive-voice.ptz.zip`, each on its own track playing the reference pattern.
fn build_scaled_subtractive_snapshot(
    instrument_count: usize,
) -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
    assert!(instrument_count >= 1);
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("expected native project".into());
    };
    let mut candidate = document.into_candidate();
    if instrument_count > 1 {
        let template_inst = candidate.instruments[0].clone();
        let template_track = candidate
            .tracks
            .iter()
            .find_map(|track| match track {
                Track::Instrument(inst_track) => Some(inst_track.clone()),
                Track::Automation(_) => None,
            })
            .ok_or("missing template instrument track")?;
        let template_placement = candidate
            .placements
            .iter()
            .find_map(|placement| match placement {
                Placement::Pattern(pat) => Some(pat.clone()),
                Placement::Automation(_) => None,
            })
            .ok_or("missing template pattern placement")?;

        let mut authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        for copy_index in 1..instrument_count {
            let mut inst = template_inst.clone();
            inst.id = batch.allocate::<InstrumentId>()?;
            inst.name = format!("{} Copy {}", template_inst.name, copy_index + 1);
            inst.patch.id = batch.allocate::<PatchId>()?;
            inst.patch.graph = clone_graph_with_fresh_ids(&template_inst.patch.graph, &mut batch)?;
            inst.channel.id = batch.allocate::<ChannelId>()?;
            inst.channel.inserts =
                clone_graph_with_fresh_ids(&template_inst.channel.inserts, &mut batch)?;
            inst.channel.insert_order = inst.channel.inserts.nodes.iter().map(|n| n.id).collect();

            let track_id = batch.allocate::<TrackId>()?;
            let mut track: InstrumentTrack = template_track.clone();
            track.id = track_id;
            track.instrument = Some(inst.id);
            track.metadata.name = format!("Track {}", copy_index + 1);

            let mut placement: PatternPlacement = template_placement.clone();
            placement.id = batch.allocate::<PlacementId>()?;
            placement.track = track_id;

            candidate.instruments.push(inst);
            candidate.tracks.push(Track::Instrument(track));
            candidate.placements.push(Placement::Pattern(placement));
        }
        batch.commit(&mut authority)?;
        candidate.allocation = authority.snapshot().clone();
    }

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    Ok(registry.open(candidate, assets)?.snapshot())
}

fn render_window(
    playback: &mut ArrangementPlayback,
    start_tick: SongTick,
    blocks: usize,
) -> Result<(f64, u128, f32), Box<dyn std::error::Error>> {
    if start_tick.as_u64() > 0 {
        playback.seek(start_tick)?;
    }
    let mut pcm = Vec::with_capacity(blocks * BLOCK_FRAMES * 2);
    let mut block = [0.0_f32; BLOCK_FRAMES * 2];
    let started = Instant::now();
    for _ in 0..blocks {
        let _progress = playback.render(&mut block, true)?;
        pcm.extend_from_slice(&block);
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let (digest, peak) = pcm_digest(&pcm);
    Ok((elapsed_ms, digest, peak))
}

#[test]
fn synthetic_multi_instrument_scaling_metrics_and_determinism()
-> Result<(), Box<dyn std::error::Error>> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut rows = Vec::new();
    for count in [1_usize, 2, 4, 8] {
        let snapshot = build_scaled_subtractive_snapshot(count)?;
        let program = PreparedArrangementProgram::compile(&snapshot, rate)?;
        let metrics = PlanMetrics::from_plan(program.plan());
        assert_eq!(
            metrics.voice_group_grants,
            if count > 1 { count } else { 0 },
            "multi-instrument graphs declare one disjoint grant per instrument"
        );
        assert_eq!(metrics.voice_instances, u32::try_from(count * 8)?);

        // Render a short deterministic snippet and verify exact repeatability.
        let mut a = ArrangementPlayback::prepare(&snapshot, rate)?;
        let (_, digest_a, peak_a) = render_window(&mut a, SongTick::new(0), 4)?;
        a.stop()?;
        let mut b = ArrangementPlayback::prepare(&snapshot, rate)?;
        let (_, digest_b, peak_b) = render_window(&mut b, SongTick::new(0), 4)?;
        b.stop()?;
        assert_eq!(digest_a, digest_b, "PCM must be bit-identical across runs");
        assert_eq!(peak_a.to_bits(), peak_b.to_bits());
        assert!(peak_a > 0.0, "scaled fixture must produce audible signal");
        rows.push((count, metrics, digest_a));
    }

    // Print summary for easy inspection under `--nocapture` and assert linear scaling falsifier.
    let base_ops = rows[0].1.node_ops as f64;
    let master_taps = 1_usize; // One shared MasterMonitor tap per project.
    let per_instrument_taps = rows[0].1.taps - master_taps;
    for (count, metrics, digest) in &rows {
        let ratio = metrics.node_ops as f64 / base_ops;
        println!(
            "synthetic_{count:02}x8: voices={:3} grants={:2} ops={:5} node_ops={:5} ({ratio:5.2}x) mod_ops={:4} sums={:3} params={:5} taps={:4} arena={:7} digest={digest:032x}",
            metrics.voice_instances,
            metrics.voice_group_grants,
            metrics.total_ops,
            metrics.node_ops,
            metrics.modulate_ops,
            metrics.sum_groups,
            metrics.parameter_rows,
            metrics.taps,
            metrics.arena_samples,
        );
        assert!(
            ratio <= (*count as f64) * 1.1,
            "node_ops must scale linearly with identical instruments, got {ratio:.2}x for {count} instruments"
        );
        assert_eq!(
            metrics.taps,
            per_instrument_taps * count + master_taps,
            "observation taps must scale linearly with identical instruments plus one shared master monitor tap"
        );
    }
    Ok(())
}

#[test]
fn grouped_local_expansion_is_block_partition_invariant() -> Result<(), Box<dyn std::error::Error>>
{
    let rate = DeviceSampleRate::DVD_QUALITY;
    let snapshot = build_scaled_subtractive_snapshot(4)?;
    let total_frames = 512_usize;
    let mut reference: Option<Vec<f32>> = None;
    for block_frames in [1_usize, 37, 64, 128, 240, 256] {
        let mut playback = ArrangementPlayback::prepare(&snapshot, rate)?;
        let mut rendered = Vec::with_capacity(total_frames * 2);
        let mut buf = vec![0.0_f32; block_frames * 2];
        while rendered.len() < total_frames * 2 {
            let remaining_frames = (total_frames * 2 - rendered.len()) / 2;
            let take = remaining_frames.min(block_frames);
            let _ = playback.render(&mut buf[..take * 2], true)?;
            rendered.extend_from_slice(&buf[..take * 2]);
        }
        playback.stop()?;
        let (digest, peak) = pcm_digest(&rendered);
        assert!(peak > 0.0);
        if let Some(expected) = &reference {
            assert_eq!(
                &rendered, expected,
                "4-instrument grouped render drifted at block size {block_frames} (digest={digest:032x})"
            );
        } else {
            reference = Some(rendered);
        }
    }
    Ok(())
}

/// Pre-P2 dense-expansion bit-exact 128-bit FNV-1a PCM digests (48 kHz, 200 ms = 40 x 240 frames).
/// Any optimization (P2 instrument-local voice expansion, P3/P4 fast paths) must preserve these
/// bit-for-bit on every qualified graph.
const BASELINE_SYNTH_DIGESTS: &[(usize, u128)] = &[
    (1, 0x4030_b104_72c3_665a_57f3_b9aa_0a51_3cf5),
    (2, 0xc0ee_1824_c003_1843_4f99_0ebe_1598_0d39),
    (4, 0x8a4e_25e9_afb1_d37c_7f96_ba2a_e7f6_5859),
    (8, 0x1b82_5a44_dd46_0c64_7e9c_abad_f6c1_18fd),
    (13, 0x6ca5_f003_3bd5_9b33_3276_3426_6427_2bf5),
];

/// Pre-P2 dense-expansion bit-exact PCM digests `(label, rel_path, open_digest, mid_digest)`.
const BASELINE_CORPUS_PROJECTS: &[(&str, &str, u128, u128)] = &[
    (
        "subtractive-voice",
        "fixtures/native-projects/subtractive-voice.ptz.zip",
        0x4030_b104_72c3_665a_57f3_b9aa_0a51_3cf5,
        0x0f33_1f25_7bd1_c14b_b5d6_b9ff_0167_1399,
    ),
    (
        "Ornament Demo",
        "assets/examples/native-projects/Ornament Demo.ptz.zip",
        0x98b8_7f8c_0a67_ed47_0a8e_29f7_5cba_5795,
        0x84ac_116c_7acc_ba5b_c49a_2a17_1a8c_a99d,
    ),
    (
        "Sidechain Demo",
        "assets/examples/native-projects/Sidechain Demo.ptz.zip",
        0x403f_b666_c18f_32ae_4e2f_ece5_7dc7_2680,
        0xb294_addc_fc4b_c297_1892_f864_d48b_c2c3,
    ),
    (
        "Classic Amiga module",
        "assets/examples/native-projects/Classic Amiga module.ptz.zip",
        0xdbe7_fbb1_dda3_d136_1208_1f1e_9633_5ff2,
        0xfb6d_5775_7ba7_0524_1fce_2eae_022e_f4c2,
    ),
    (
        "echoing",
        "assets/examples/native-projects/echoing.ptz.zip",
        0xaa11_6df2_0c42_1003_0ef4_873c_f0cb_feb7,
        0x4794_986a_793b_54d6_b13c_671d_a12f_1fe4,
    ),
    (
        "Neon Horizon",
        "assets/examples/native-projects/Neon Horizon.ptz.zip",
        0x31c1_265d_5172_0ea9_67b5_468b_4943_b6cd,
        0x741a_f3e5_d26e_defe_df2e_57d9_178f_5035,
    ),
    (
        "Neuro F#m 174-extended",
        "assets/examples/native-projects/Neuro F#m 174-extended.ptz.zip",
        0x213d_bdb6_6332_1f29_a84f_c7cf_e216_11b7,
        0xda3e_11a7_ccbf_6bc5_1357_924c_6a24_e45e,
    ),
];

#[test]
#[ignore = "release performance and PCM baseline benchmark; run with cargo test -p perty_render --release --test perf_baseline -- --ignored --nocapture"]
fn corpus_and_scaling_baseline_benchmark() -> Result<(), Box<dyn std::error::Error>> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .ok_or("workspace root not found")?
        .to_path_buf();

    println!(
        "=== SYNTHETIC SCALING (N identical 8-voice subtractive instruments, 200 ms @ 48 kHz) ==="
    );
    let mut base_node_ops = None;
    for &(count, expected_digest) in BASELINE_SYNTH_DIGESTS {
        let snapshot = build_scaled_subtractive_snapshot(count)?;
        let prep_start = Instant::now();
        let program = PreparedArrangementProgram::compile(&snapshot, rate)?;
        let compile_ms = prep_start.elapsed().as_secs_f64() * 1000.0;
        let metrics = PlanMetrics::from_plan(program.plan());
        let base = *base_node_ops.get_or_insert(metrics.node_ops as f64);

        let mut playback = ArrangementPlayback::prepare(&snapshot, rate)?;
        let (open_ms, open_digest, open_peak) =
            render_window(&mut playback, SongTick::new(0), BENCH_BLOCKS)?;
        playback.stop()?;

        println!(
            "synth_{count:02}x8 | voices={:3} grants={:2} ops={:5} node_ops={:5} ({:5.2}x) mod={:4} sums={:3} params={:5} taps={:4} arena={:8} | compile={:6.1}ms render200={:6.1}ms ({:5.2}xRT) peak={:.4} digest={:032x}",
            metrics.voice_instances,
            metrics.voice_group_grants,
            metrics.total_ops,
            metrics.node_ops,
            metrics.node_ops as f64 / base,
            metrics.modulate_ops,
            metrics.sum_groups,
            metrics.parameter_rows,
            metrics.taps,
            metrics.arena_samples,
            compile_ms,
            open_ms,
            open_ms / 200.0,
            open_peak,
            open_digest,
        );
        assert_eq!(
            open_digest, expected_digest,
            "synth_{count:02}x8 PCM drifted from dense baseline"
        );
    }

    println!(
        "\n=== PLAYABLE CORPUS & EXAMPLE PROJECTS (200 ms opening + 200 ms mid-song @ 48 kHz) ==="
    );
    for &(label, rel_path, expected_open, expected_mid) in BASELINE_CORPUS_PROJECTS {
        let bytes = fs::read(workspace_root.join(rel_path))?;
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT)?
        else {
            return Err(format!("{label}: expected native project").into());
        };
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let snapshot = registry.open(document.into_candidate(), assets)?.snapshot();

        let compile_start = Instant::now();
        let program = PreparedArrangementProgram::compile(&snapshot, rate)?;
        let compile_ms = compile_start.elapsed().as_secs_f64() * 1000.0;
        let metrics = PlanMetrics::from_plan(program.plan());

        let mut playback = ArrangementPlayback::prepare(&snapshot, rate)?;
        let end_tick = playback.end_tick().as_u64();
        let mid_tick = SongTick::new(
            ((end_tick / 4) / SongTick::TICKS_PER_QUARTER) * SongTick::TICKS_PER_QUARTER,
        );
        let (open_ms, open_digest, open_peak) =
            render_window(&mut playback, SongTick::new(0), BENCH_BLOCKS)?;
        let (mid_ms, mid_digest, mid_peak) = render_window(&mut playback, mid_tick, BENCH_BLOCKS)?;
        playback.stop()?;

        let pred = program.plan().predicted_quantum_cost_ratio().as_f32();
        println!(
            "{label:24} | voices={:3} grants={:2} ops={:5} node_ops={:5} mod={:4} cap={:4} fb={:2} prep={:3} inst_g={:3} sums={:3} params={:5}({:3}a) taps={:4}({:3}a) arena={:8} bufs={:5} pred={:4.2}xRT",
            metrics.voice_instances,
            metrics.voice_group_grants,
            metrics.total_ops,
            metrics.node_ops,
            metrics.modulate_ops,
            metrics.capture_ops,
            metrics.feedback_ops,
            metrics.prepared_nodes,
            metrics.instance_groups,
            metrics.sum_groups,
            metrics.parameter_rows,
            metrics.parameter_addresses,
            metrics.taps,
            metrics.tap_addresses,
            metrics.arena_samples,
            metrics.buffer_count,
            pred,
        );
        println!(
            "  compile={:6.1}ms | open200={:6.1}ms ({:5.2}xRT) peak={:.4} digest={:032x} | mid@{:6}t={:6.1}ms ({:5.2}xRT) peak={:.4} digest={:032x}",
            compile_ms,
            open_ms,
            open_ms / 200.0,
            open_peak,
            open_digest,
            mid_tick.as_u64(),
            mid_ms,
            mid_ms / 200.0,
            mid_peak,
            mid_digest,
        );
        println!("  top kernels: {}", metrics.top_kernels(8));
        assert_eq!(
            open_digest, expected_open,
            "{label} opening 200 ms PCM drifted from dense baseline"
        );
        assert_eq!(
            mid_digest, expected_mid,
            "{label} mid-song 200 ms PCM drifted from dense baseline"
        );
    }

    Ok(())
}

#[test]
#[ignore = "A/B breakdown between voice-scoped DSP and channel/bus/master effects"]
fn profile_voice_vs_effects_breakdown() -> Result<(), Box<dyn std::error::Error>> {
    use perty_project::values::VoiceLimit;

    let rate = DeviceSampleRate::DVD_QUALITY;
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .ok_or("workspace root not found")?
        .to_path_buf();

    for (label, rel_path) in [
        (
            "Neon Horizon",
            "assets/examples/native-projects/Neon Horizon.ptz.zip",
        ),
        (
            "Neuro F#m 174-extended",
            "assets/examples/native-projects/Neuro F#m 174-extended.ptz.zip",
        ),
    ] {
        let bytes = fs::read(workspace_root.join(rel_path))?;
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT)?
        else {
            return Err("expected native project".into());
        };
        let base = document.into_candidate();

        let mut no_fx = base.clone();
        for inst in &mut no_fx.instruments {
            inst.channel.inserts.nodes.clear();
            inst.channel.inserts.edges.clear();
            inst.channel.inserts.output = None;
            inst.channel.insert_order.clear();
        }
        for ret in &mut no_fx.returns {
            ret.effects.nodes.clear();
            ret.effects.edges.clear();
            ret.effects.output = None;
            ret.effect_order.clear();
        }
        no_fx.master.effects.nodes.clear();
        no_fx.master.effects.edges.clear();
        no_fx.master.effects.output = None;
        no_fx.master.effect_order.clear();
        no_fx.editor.layouts.clear();

        let mut silent_fx = base.clone();
        for pattern in &mut silent_fx.patterns {
            pattern.notes.clear();
            pattern.note_order.clear();
        }
        silent_fx.editor.note_lanes.clear();

        let mut one_voice_fx_silent = silent_fx.clone();
        for inst in &mut one_voice_fx_silent.instruments {
            inst.performance.max_voices = VoiceLimit::try_from(1)?;
        }

        let mut silent_no_fx = no_fx.clone();
        for pattern in &mut silent_no_fx.patterns {
            pattern.notes.clear();
            pattern.note_order.clear();
        }
        silent_no_fx.editor.note_lanes.clear();

        let mut one_voice_no_fx_silent = silent_no_fx.clone();
        for inst in &mut one_voice_no_fx_silent.instruments {
            inst.performance.max_voices = VoiceLimit::try_from(1)?;
        }

        println!("\n=== A/B BREAKDOWN: {label} (200 ms @ 48 kHz) ===");
        for (variant, candidate, has_mid) in [
            ("full (8v + FX, song)  ", base, true),
            ("8v + NO FX (song)     ", no_fx, true),
            ("8v + FX (silent)      ", silent_fx, false),
            ("1v + FX (silent)      ", one_voice_fx_silent, false),
            ("8v + NO FX (silent)   ", silent_no_fx, false),
            ("1v + NO FX (silent)   ", one_voice_no_fx_silent, false),
        ] {
            let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
            let snapshot = registry.open(candidate, assets.clone())?.snapshot();
            let program = PreparedArrangementProgram::compile(&snapshot, rate)?;
            let metrics = PlanMetrics::from_plan(program.plan());
            let mut playback = ArrangementPlayback::prepare(&snapshot, rate)?;
            let end_tick = playback.end_tick().as_u64();
            let mid_tick = SongTick::new(
                ((end_tick / 4) / SongTick::TICKS_PER_QUARTER) * SongTick::TICKS_PER_QUARTER,
            );
            let (open_ms, _, _) = render_window(&mut playback, SongTick::new(0), BENCH_BLOCKS)?;
            let mid_ms = if has_mid {
                render_window(&mut playback, mid_tick, BENCH_BLOCKS)?.0
            } else {
                0.0
            };
            playback.stop()?;
            println!(
                "  {variant} | ops={:4} params={:4} | open={:6.1}ms ({:4.2}xRT) | mid={:6.1}ms ({:4.2}xRT)",
                metrics.total_ops,
                metrics.parameter_rows,
                open_ms,
                open_ms / 200.0,
                mid_ms,
                mid_ms / 200.0,
            );
        }
    }
    Ok(())
}

#[test]
fn predicted_quantum_cost_distinguishes_neon_and_neuro_with_same_voice_count()
-> Result<(), Box<dyn std::error::Error>> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .ok_or("workspace root not found")?
        .to_path_buf();

    let compile_ratio = |rel_path: &str| -> Result<(u32, f32), Box<dyn std::error::Error>> {
        let bytes = fs::read(workspace_root.join(rel_path))?;
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT)?
        else {
            return Err("expected native project".into());
        };
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let snapshot = registry.open(document.into_candidate(), assets)?.snapshot();
        let program = PreparedArrangementProgram::compile(&snapshot, rate)?;
        let plan = program.plan();
        Ok((
            plan.voice_instances().get(),
            plan.predicted_quantum_cost_ratio().as_f32(),
        ))
    };

    let (sub_voices, sub_pred) =
        compile_ratio("fixtures/native-projects/subtractive-voice.ptz.zip")?;
    let (neon_voices, neon_pred) =
        compile_ratio("assets/examples/native-projects/Neon Horizon.ptz.zip")?;
    let (neuro_voices, neuro_pred) =
        compile_ratio("assets/examples/native-projects/Neuro F#m 174-extended.ptz.zip")?;

    assert_eq!(sub_voices, 8);
    assert_eq!(neon_voices, 104);
    assert_eq!(
        neon_voices, neuro_voices,
        "falsifier requires Neon Horizon and Neuro F#m to share identical voice counts"
    );
    assert!(
        sub_pred < neon_pred && neon_pred < neuro_pred,
        "expected monotonic execution-aware predictions: sub={sub_pred:.4}, neon={neon_pred:.4}, neuro={neuro_pred:.4}"
    );
    assert!(
        neuro_pred >= neon_pred * 1.5,
        "Neuro F#m (36 MinBlep lanes, 14 high-drive filters, 40 FX) must predict >=1.5x Neon Horizon: neon={neon_pred:.4}, neuro={neuro_pred:.4}"
    );
    assert!(
        (0.15..=0.55).contains(&neon_pred),
        "Neon Horizon prediction out of calibrated range: {neon_pred:.4}"
    );
    assert!(
        (0.35..=0.95).contains(&neuro_pred),
        "Neuro F#m prediction out of calibrated range: {neuro_pred:.4}"
    );
    Ok(())
}
