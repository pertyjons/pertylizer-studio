use super::*;

#[test]
fn canonical_full_width_seed_and_voice_golden() {
    let namespace = crate::logical::ProjectNamespace::from_bytes(std::array::from_fn(|i| {
        u8::try_from(i).unwrap()
    }));
    let node = LogicalNodeIdentity::new(namespace, 0xfedc_ba98_7654_3210).unwrap();
    let identity =
        CanonicalScriptIdentity::new(node, ScriptStateId::new(0x8877_6655_4433_2211)).unwrap();
    let project = ProjectSeed::new(0x0102_0304_0506_0708);
    let seed = identity.seed(project);
    assert_eq!(seed.as_u64(), 0x0ed3_4931_f292_b17e);
    assert_eq!(
        seed.for_voice(ScriptVoiceId::ZERO).as_u64(),
        0x089f_8c43_de1b_2601
    );
    assert_eq!(
        seed.for_voice(ScriptVoiceId::new(7)).as_u64(),
        0xb975_b5c6_bf3f_d818
    );
    // Each fixed-word fold is bijective. Single-word changes cannot alias
    // before the VM's deliberate 24-bit draw reduction.
    for index in 0..16 {
        let mut bytes = namespace.as_bytes();
        bytes[index] ^= 0x80;
        let node = LogicalNodeIdentity::new(
            crate::logical::ProjectNamespace::from_bytes(bytes),
            node.ordinal(),
        )
        .unwrap();
        assert_ne!(
            CanonicalScriptIdentity::new(node, identity.state())
                .unwrap()
                .seed(project),
            seed
        );
    }
    for bit in 0..64 {
        let changed = identity.state().as_u64() ^ (1 << bit);
        assert_ne!(
            CanonicalScriptIdentity::new(node, ScriptStateId::new(changed))
                .unwrap()
                .seed(project),
            seed
        );
        let changed_node =
            LogicalNodeIdentity::new(namespace, node.ordinal() ^ (1 << bit)).unwrap();
        assert_ne!(
            CanonicalScriptIdentity::new(changed_node, identity.state())
                .unwrap()
                .seed(project),
            seed
        );
    }
}

#[test]
fn experimental_seed_golden_precedes_canonical_dispatch() {
    let program = ScriptIdentity::new(
        NodeId::new(10),
        ScriptStateId::new(0x8877_6655_4433_2211),
        ProjectSeed::new(0x0102_0304_0506_0708),
    )
    .compile_control(
        "out = rand(0, 1)",
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        &[],
    )
    .unwrap();
    assert_eq!(program.seed().as_u64(), 0x9f29_4d18_645a_2571);
}
