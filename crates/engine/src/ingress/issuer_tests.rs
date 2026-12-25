use super::*;
#[test]
fn ingress_store_issuer_is_unique_under_concurrent_last_ids_and_refuses_permanently() {
    crate::issuer_controls::assert_u64_issuer_exhaustion(|counter| {
        issue_ingress_store_id_from(counter).map(|identity| identity.0)
    });
}
