use super::*;
use crate::{
    note_grid::NoteRandomSeed,
    note_random::{NodeRandomDomain, NoteRandomContext},
    values::ProjectSeed,
};

fn source() -> LogicalNoteOccurrence {
    LogicalNoteOccurrence {
        namespace: ProjectNamespace::from_bytes([
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
        ]),
        placement: Some(PlacementId::try_from(5).unwrap()),
        pattern: PatternId::try_from(6).unwrap(),
        placement_pass: PlacementPass::new(2),
        transport_pass: TransportPass::new(3),
        origin: NoteOrigin::Authored(NoteId::try_from(7).unwrap()),
        path: vec![
            EmissionStep::Ornament {
                hit: EmissionOrdinal::new(0),
            },
            EmissionStep::Node {
                host: NoteHost::Note(NoteId::try_from(7).unwrap()),
                node: NodeId::try_from(8).unwrap(),
                role: EmissionRole::ChordTone(EmissionOrdinal::new(2)),
            },
            EmissionStep::Node {
                host: NoteHost::Pattern(PatternId::try_from(6).unwrap()),
                node: NodeId::try_from(9).unwrap(),
                role: EmissionRole::ArpeggiatorVoice {
                    step_tick: LocalNoteTick::new(-240),
                    voice: EmissionOrdinal::new(1),
                },
            },
        ],
    }
}
#[test]
fn script_vm_seed_matches_independent_sha256_and_splitmix_golden() {
    // Python hashlib/struct fixed-width oracle, domain 6, both passes and
    // fixed local role seed zero. VM initialization uses instance zero.
    let base = source();
    let owner = NoteHost::Pattern(base.pattern);
    let node = NodeId::try_from(10).unwrap();
    let context = NoteRandomContext::new(ProjectSeed::new(0x0102_0304_0506_0708));
    let draw = context.node_draw(
        NodeRandomDomain::ScriptEvent,
        &base,
        owner,
        node,
        NoteRandomSeed::new(0),
    );
    assert_eq!(
        draw.fingerprint(),
        [
            0xd8, 0x35, 0x3e, 0x15, 0xaf, 0xb7, 0xdd, 0x90, 0xef, 0xcd, 0xc0, 0x08, 0x40, 0xee,
            0xaf, 0x9d, 0xc2, 0x1c, 0x3c, 0x77, 0x44, 0xb7, 0x54, 0x32, 0x27, 0xaa, 0xec, 0x4a,
            0xdd, 0xac, 0x86, 0xb5
        ]
    );
    assert_eq!(draw.vm_seed().get(), 0xd8353e15afb7dd90);
    let (program, _) = perty_script::compile_note_portable("out.vel = rand(0, 1)").unwrap();
    let actual = program
        .unwrap()
        .eval_note(
            &[],
            &mut perty_script::RegisterFile::new(0, draw.vm_seed().get()),
        )
        .unwrap();
    assert_eq!(actual.vel.unwrap().to_bits(), 0x3d5e4b60);
    for (context, owner, node) in [
        (context, NoteHost::Note(NoteId::try_from(7).unwrap()), node),
        (
            context,
            owner,
            NodeId::try_from((1_u64 << 63) + 10).unwrap(),
        ),
        (
            NoteRandomContext::new(ProjectSeed::new(1_u64 << 63)),
            owner,
            node,
        ),
    ] {
        assert_ne!(
            draw.fingerprint(),
            context
                .node_draw(
                    NodeRandomDomain::ScriptEvent,
                    &base,
                    owner,
                    node,
                    NoteRandomSeed::new(0)
                )
                .fingerprint()
        );
    }
    for changed in [
        LogicalNoteOccurrence {
            placement_pass: PlacementPass::new(3),
            ..base.clone()
        },
        LogicalNoteOccurrence {
            transport_pass: TransportPass::new(4),
            ..base.clone()
        },
        LogicalNoteOccurrence {
            namespace: ProjectNamespace::from_bytes([1; 16]),
            ..base.clone()
        },
    ] {
        assert_ne!(
            draw.fingerprint(),
            context
                .node_draw(
                    NodeRandomDomain::ScriptEvent,
                    &changed,
                    owner,
                    node,
                    NoteRandomSeed::new(0)
                )
                .fingerprint()
        );
    }
}
fn fingerprint(source: &LogicalNoteOccurrence) -> [u8; 32] {
    NoteRandomContext::new(ProjectSeed::new(0x0102_0304_0506_0708))
        .node_draw(
            NodeRandomDomain::HumanizeVelocity,
            source,
            NoteHost::Pattern(PatternId::try_from(6).unwrap()),
            NodeId::try_from(10).unwrap(),
            NoteRandomSeed::new(0x1112_1314_1516_1718),
        )
        .fingerprint()
}
#[test]
fn native_note_random_v1_matches_an_independently_encoded_golden_vector() {
    // Python hashlib/struct oracle over the documented v1 fields, not Rust's
    // Debug/Hash/serde output. This pins signs, byte order, tags and framing.
    assert_eq!(
        fingerprint(&source()),
        [
            0x4a, 0xbc, 0x14, 0x94, 0xc7, 0x28, 0xd7, 0xfe, 0x4f, 0xea, 0x44, 0x87, 0x45, 0x86,
            0xe6, 0x73, 0x37, 0x29, 0x75, 0x6d, 0xf3, 0xe8, 0x74, 0x9b, 0xea, 0x0a, 0x4e, 0x8f,
            0x55, 0x82, 0xd8, 0x6c
        ]
    );
}
#[test]
fn full_width_namespace_ids_origins_and_emission_coordinates_enter_the_draw() {
    let base = source();
    let expected = fingerprint(&base);
    let mut variants = vec![];
    for byte in 0..16 {
        let mut changed = base.clone();
        let mut bytes = *changed.namespace.as_bytes();
        bytes[byte] ^= 0x80;
        changed.namespace = ProjectNamespace::from_bytes(bytes);
        variants.push(changed);
    }
    let mut changed = base.clone();
    changed.placement = Some(PlacementId::try_from((1_u64 << 63) + 5).unwrap());
    variants.push(changed);
    let mut changed = base.clone();
    changed.placement = None;
    variants.push(changed);
    let mut changed = base.clone();
    changed.pattern = PatternId::try_from((1_u64 << 63) + 6).unwrap();
    variants.push(changed);
    let mut changed = base.clone();
    changed.origin = NoteOrigin::Authored(NoteId::try_from((1_u64 << 63) + 7).unwrap());
    variants.push(changed);
    for trigger in [-240, -239] {
        let mut changed = base.clone();
        changed.origin = NoteOrigin::Generated {
            host: NoteHost::Pattern(base.pattern),
            node: NodeId::try_from(8).unwrap(),
            trigger: LocalNoteTick::new(trigger),
        };
        variants.push(changed);
    }
    for role in [
        EmissionRole::ChordTone(EmissionOrdinal::new(3)),
        EmissionRole::DelayEcho(EmissionOrdinal::new(2)),
        EmissionRole::RatchetHit(EmissionOrdinal::new(2)),
        EmissionRole::ArpeggiatorVoice {
            step_tick: LocalNoteTick::new(-239),
            voice: EmissionOrdinal::new(1),
        },
    ] {
        let mut changed = base.clone();
        changed.path[1] = EmissionStep::Node {
            host: NoteHost::Note(NoteId::try_from(7).unwrap()),
            node: NodeId::try_from(8).unwrap(),
            role,
        };
        variants.push(changed);
    }
    let mut changed = base.clone();
    changed.path.reverse();
    variants.push(changed);
    let mut changed = base.clone();
    changed.path.pop();
    variants.push(changed);
    let mut changed = base.clone();
    changed.path[0] = EmissionStep::Ornament {
        hit: EmissionOrdinal::new(1),
    };
    variants.push(changed);
    for variant in variants {
        assert_ne!(fingerprint(&variant), expected);
    }
}
#[test]
fn pass_policy_and_node_domains_are_explicit_and_probability_endpoints_are_exact() {
    let base = source();
    let mut repeated = base.clone();
    repeated.placement_pass = PlacementPass::new(9);
    repeated.transport_pass = TransportPass::new(10);
    let random = NoteRandomContext::new(ProjectSeed::new(1));
    assert_ne!(
        random.note_probability(&base).fingerprint(),
        random.note_probability(&repeated).fingerprint()
    );
    let owner = NoteHost::Pattern(base.pattern);
    let node = NodeId::try_from(10).unwrap();
    let seed = NoteRandomSeed::new(1);
    let mut domains = std::collections::BTreeSet::new();
    for domain in [
        NodeRandomDomain::GraphProbability,
        NodeRandomDomain::HumanizeVelocity,
        NodeRandomDomain::HumanizeDuration,
    ] {
        let draw = random.node_draw(domain, &base, owner, node, seed);
        assert_eq!(
            draw.fingerprint(),
            random
                .node_draw(domain, &repeated, owner, node, seed)
                .fingerprint()
        );
        assert!((0.0..1.0).contains(&draw.unit()));
        assert!(!draw.keeps(crate::sampling::UnitValue::MIN));
        assert!(draw.keeps(crate::sampling::UnitValue::MAX));
        domains.insert(draw.fingerprint());
    }
    assert_eq!(domains.len(), 3);
    let original = random
        .node_draw(NodeRandomDomain::HumanizeVelocity, &base, owner, node, seed)
        .fingerprint();
    for (context, owner, node, seed) in [
        (
            NoteRandomContext::new(ProjectSeed::new(2)),
            owner,
            node,
            seed,
        ),
        (
            random,
            NoteHost::Note(NoteId::try_from(6).unwrap()),
            node,
            seed,
        ),
        (
            random,
            owner,
            NodeId::try_from((1_u64 << 63) + 10).unwrap(),
            seed,
        ),
        (random, owner, node, NoteRandomSeed::new((1_u64 << 63) + 1)),
    ] {
        assert_ne!(
            context
                .node_draw(NodeRandomDomain::HumanizeVelocity, &base, owner, node, seed)
                .fingerprint(),
            original
        );
    }
}
