use super::*;
#[test]
fn arpeggiator_draw_keeps_complete_namespace_identity_seed_and_step() {
    let context = NoteRandomContext::new(ProjectSeed::new(0));
    let key = ArpRandomKey {
        namespace: ProjectNamespace::from_bytes([0; 16]),
        placement: Some(PlacementId::try_from(1).unwrap()),
        pattern: PatternId::try_from(2).unwrap(),
        host: NoteHost::Pattern(PatternId::try_from(2).unwrap()),
        node: NodeId::try_from(3).unwrap(),
        trigger: LocalNoteTick::new(-5),
        anchor: LocalNoteTick::new(-9),
    };
    let base = context.arpeggiator_draw(key);
    let mut keys = vec![];
    for byte in 0..16 {
        let mut namespace = [0; 16];
        namespace[byte] = 1;
        keys.push(ArpRandomKey {
            namespace: ProjectNamespace::from_bytes(namespace),
            ..key
        });
    }
    keys.extend([
        ArpRandomKey {
            placement: Some(PlacementId::try_from((1_u64 << 48) + 1).unwrap()),
            ..key
        },
        ArpRandomKey {
            placement: None,
            ..key
        },
        ArpRandomKey {
            pattern: PatternId::try_from((1_u64 << 48) + 2).unwrap(),
            ..key
        },
        ArpRandomKey {
            node: NodeId::try_from((1_u64 << 48) + 3).unwrap(),
            ..key
        },
        ArpRandomKey {
            host: NoteHost::Note(crate::identity::NoteId::try_from(2).unwrap()),
            ..key
        },
        ArpRandomKey {
            trigger: LocalNoteTick::new(-4),
            ..key
        },
        ArpRandomKey {
            anchor: LocalNoteTick::new(-8),
            ..key
        },
    ]);
    for changed in keys {
        assert_ne!(base, context.arpeggiator_draw(changed));
    }
    assert_ne!(
        base,
        NoteRandomContext::new(ProjectSeed::new(1_u64 << 63)).arpeggiator_draw(key)
    );
    assert_eq!(
        context.arpeggiator_choice(key, NonZeroU32::new(1).unwrap()),
        0
    );
}
#[test]
fn draw_extremes_never_round_to_one_and_have_exact_probability_boundaries() {
    let zero = NoteRandomDraw([0; 32]);
    let maximum = NoteRandomDraw([255; 32]);
    assert_eq!(zero.unit(), 0.0);
    assert_eq!(zero.bipolar(), -1.0);
    assert_eq!(maximum.unit(), f32::from_bits(0x3f7f_ffff));
    assert!(!zero.keeps(UnitValue::MIN));
    assert!(maximum.keeps(UnitValue::MAX));
}
