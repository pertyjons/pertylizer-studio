use super::*;

#[test]
fn unit_is_in_range_and_reproducible() {
    for seed in [0u64, 1, 42, 1_000_000, u64::MAX, SPLITMIX_GAMMA] {
        let v = splitmix64_unit(seed);
        assert!((0.0..1.0).contains(&v), "seed {seed} → {v} out of [0,1)");
        assert_eq!(v, splitmix64_unit(seed), "must be reproducible");
    }
}

#[test]
fn mix_decorrelates_adjacent_seeds() {
    assert_ne!(splitmix64(1), splitmix64(2));
    assert_ne!(splitmix64(0), 0);
}
