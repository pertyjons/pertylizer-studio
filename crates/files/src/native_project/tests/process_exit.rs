//! Manual publication across a process exit.
use super::*;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn guarded_manual_publication_survives_process_exit_before_and_after_replace() {
    const SOURCE: &str = "PERTYLIZER_TEST_MANUAL_SOURCE";
    const TARGET: &str = "PERTYLIZER_TEST_MANUAL_TARGET";
    const STEP: &str = "PERTYLIZER_TEST_MANUAL_STEP";
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(4);
    grants.saves.recovery_inspections = RecoverySlotCount::new(4);
    if let Some(source) = std::env::var_os(SOURCE) {
        let source = std::path::PathBuf::from(source);
        let target = std::path::PathBuf::from(std::env::var_os(TARGET).unwrap());
        let root = NativeRecoveryRoot::new(source.with_file_name("recovery")).unwrap();
        let mut files = NativeProjectFiles::guarded_with_recovery(grants, root).unwrap();
        let doc = files.open(path(&source)).unwrap();
        let _prior_revision = edit_pitch(&mut files, &doc);
        let expected = files.snapshot(&doc).unwrap().revision().expected();
        let _autosave = files.save(&doc, expected, SaveIntent::Autosave).unwrap();
        let intent = if source == target {
            SaveIntent::Save
        } else {
            SaveIntent::SaveAs(path(&target))
        };
        crate::io::atomic::crash_probe::arm(format!("archive/{}", std::env::var(STEP).unwrap()));
        let _unexpected = files.save(&doc, expected, intent).unwrap();
        panic!("child missed requested publication cut");
    }
    for save_as in [false, true] {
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
            let replaced = matches!(step, "after-replace" | "after-directory-sync");
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("Source.ptz.zip");
            seed(&source);
            let old = fs::read(&source).unwrap();
            let target = if save_as {
                dir.path().join("Other.ptz.zip")
            } else {
                source.clone()
            };
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","native_project::tests::process_exit::guarded_manual_publication_survives_process_exit_before_and_after_replace"])
                .env(SOURCE,&source).env(TARGET,&target).env(STEP,step).output().unwrap();
            assert_eq!(
                output.status.code(),
                Some(75),
                "{step}: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            let mut restarted = NativeProjectFiles::guarded_with_recovery(
                grants,
                NativeRecoveryRoot::new(source.with_file_name("recovery")).unwrap(),
            )
            .unwrap();
            let offer = match restarted.discover_recovery().unwrap() {
                RecoveryDiscovery::Offer(id) | RecoveryDiscovery::Inspection(id) => id,
                RecoveryDiscovery::Exhausted => panic!("missing pending recovery at {step}"),
            };
            let restored = restarted.preview_recovery(&offer).unwrap();
            assert_eq!(
                restored.document().data().patterns[0].notes[0].pitch,
                perty_core::MidiNote::new(61).unwrap()
            );
            if save_as || !replaced {
                assert_eq!(fs::read(&source).unwrap(), old);
            }
            if !replaced {
                assert_eq!(target.exists(), !save_as);
            } else {
                let mut file = fs::File::open(&target).unwrap();
                let archive::DecodedArchive::Native {
                    document,
                    assets,
                    publication,
                } = archive::decode(&mut file, ArchiveLimits::DEFAULT).unwrap()
                else {
                    panic!("expected native project")
                };
                assert_ne!(
                    publication,
                    perty_project::format::PublicationId::from([7; 32])
                );
                assert_eq!(
                    document.data().patterns[0].notes[0].pitch,
                    perty_core::MidiNote::new(61).unwrap()
                );
                assert!(assets.iter().next().is_some());
            }
        }
    }
}
