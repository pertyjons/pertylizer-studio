//! Capture publication across a process exit.
use super::*;

#[test]
fn process_exit_at_archive_and_head_publication_boundaries_recovers_complete_old_or_new_capture() {
    const ROOT: &str = "PERTYLIZER_TEST_RECOVERY_PROCESS_ROOT";
    const POINT: &str = "PERTYLIZER_TEST_RECOVERY_PROCESS_CUT";
    if let Some(root) = std::env::var_os(ROOT) {
        let store = RecoveryStore::open(root.into(), ArchiveLimits::DEFAULT).unwrap();
        let line = store.lines().unwrap().next().unwrap().unwrap();
        let (claim, head) = store.claim(line).unwrap();
        let (mut candidate, assets) = fixture::fixture();
        candidate.metadata.name = "Next capture".into();
        let document = candidate.validate(&assets).unwrap();
        crate::io::atomic::crash_probe::arm(std::env::var(POINT).unwrap());
        let _unexpected_publication = store
            .publish(&claim, &head, &document, &assets, Association::Untitled {})
            .unwrap();
        panic!("child missed the requested publication boundary")
    }
    for kind in ["archive", "head"] {
        for step in [
            "before-temp",
            "before-payload",
            "after-payload",
            "before-file-sync",
            "after-file-sync",
            "before-replace",
            "after-replace",
            "after-directory-sync",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let line = {
                let store = store(&dir);
                let claim = store
                    .new_line(RecoveryLineSeed::generate().unwrap())
                    .unwrap();
                let _first = publish(&store, &claim, &store.observe(&claim).unwrap());
                claim.id()
            };
            let cut = format!("{kind}/{step}");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "io::native_recovery::tests::process_exit::process_exit_at_archive_and_head_publication_boundaries_recovers_complete_old_or_new_capture", "--nocapture"])
                .env(ROOT, dir.path()).env(POINT, &cut).output().unwrap();
            assert_eq!(
                output.status.code(),
                Some(75),
                "{cut}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let restarted = store(&dir);
            let (claim, head) = restarted.claim(line).unwrap();
            let DecodedArchive::Native {
                document, assets, ..
            } = restarted.load(&claim, &head).unwrap()
            else {
                panic!("expected native archive at {cut}");
            };
            let (mut candidate, expected_assets) = fixture::fixture();
            if kind == "head" && matches!(step, "after-replace" | "after-directory-sync") {
                candidate.metadata.name = "Next capture".into();
            }
            assert_eq!(
                *document,
                candidate.validate(&expected_assets).unwrap(),
                "{cut}"
            );
            for asset in expected_assets.iter() {
                assert_eq!(
                    assets.get(asset.id(), asset.encoding()).unwrap().bytes(),
                    asset.bytes(),
                    "{cut}"
                );
            }
        }
    }
}
