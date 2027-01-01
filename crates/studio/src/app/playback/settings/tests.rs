use super::*;
use std::fs;
type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn rejects_partial_unknown_and_invalid_output_files() {
    let valid =
        r#"{"version":"1","output":{"endpoint":"PipeWire","rate":"Auto","period":"Frames256"}}"#;
    assert!(serde_json::from_str::<File>(valid).is_ok());
    for bad in [
        valid.replace("\"1\"", "\"2\""),
        valid.replace("\"rate\":\"Auto\",", ""),
        valid.replace("\"Auto\"", "null"),
        valid.replace("Frames256", "Frames4096"),
        valid.replace("PipeWire", "card0"),
        valid.replace("\"rate\"", "\"x\":0,\"rate\""),
        valid.replace("\"output\"", "\"extra\":0,\"output\""),
    ] {
        assert!(serde_json::from_str::<File>(&bad).is_err(), "{bad}");
    }
}
#[test]
fn replacement_is_confirmed_backed_up_and_round_trips() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("audio.json");
    let original = b"invalid\xff";
    fs::write(&path, original)?;
    let (mut storage, warning) = Storage::load(Some(path.clone()));
    assert!(warning.is_some() && storage.applied.is_none());
    let output = Output {
        endpoint: Endpoint::PipeWire,
        rate: Rate::Hz44100,
        period: Period::Frames128,
    };
    assert!(storage.save(output, false).is_err());
    assert_eq!(fs::read(&path)?, original);
    storage.save(output, true)?;
    assert_eq!(fs::read(path.with_extension("json.bak"))?, original);
    assert_eq!(Storage::load(Some(path)).0.applied, Some(output));
    Ok(())
}
#[test]
fn refuses_external_edits_and_unreadable_files() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("audio.json");
    let (mut state, _) = Storage::load(Some(path.clone()));
    state.save(Output::default(), false)?;
    fs::write(&path, b"external edit")?;
    assert!(
        state
            .save(
                Output {
                    rate: Rate::Hz96000,
                    ..Output::default()
                },
                false
            )
            .is_err()
    );
    assert_eq!(state.applied, Some(Output::default()));
    assert_eq!(fs::read(&path)?, b"external edit");
    let (mut state, _) = Storage::load(Some(dir.path().to_owned()));
    assert!(!state.can_save());
    assert!(state.save(Output::default(), true).is_err());
    assert!(state.applied.is_none());
    Ok(())
}

#[test]
fn retry_refreshes_invalid_bytes_and_preserves_a_session_override() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("audio.json");
    fs::write(&path, b"broken")?;
    let (mut state, _) = Storage::load(Some(path.clone()));
    let session = Output {
        rate: Rate::Hz96000,
        ..Output::default()
    };
    state.applied = Some(session);
    fs::write(&path, b"changed")?;
    assert!(state.save(session, true).is_err());
    assert!(!path.with_extension("json.bak").exists());
    assert!(state.reload().is_some());
    assert_eq!(state.applied, Some(session));
    state.save(session, true)?;
    assert_eq!(fs::read(path.with_extension("json.bak"))?, b"changed");
    fs::remove_file(&path)?;
    assert!(state.save(session, false).is_err());
    assert!(state.reload().is_none());
    assert_eq!(state.applied, Some(Output::default()));
    state.save(session, false)?;
    assert_eq!(Storage::load(Some(path)).0.applied, Some(session));
    Ok(())
}

#[test]
fn a_buffer_size_tells_how_long_it_lasts() {
    assert_eq!(
        Period::Frames256.timed(Rate::Hz44100),
        "256 frames · 5.8 ms"
    );
    assert_eq!(
        Period::Frames256.timed(Rate::Auto),
        "256 frames · 5.3 ms at 48 kHz"
    );
    assert_eq!(Period::Auto.timed(Rate::Hz48000), "Auto");
}
