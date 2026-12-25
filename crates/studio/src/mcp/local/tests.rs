use super::*;
use perty_project::{authoring::symbolic::ChordQuality, note_grid::PitchClass};

#[test]
fn native_analysis_is_read_only_and_bound_to_one_open_lifetime() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("source.ptz.zip");
    let bytes = include_bytes!("../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    std::fs::write(&path, bytes)?;
    let first = Library::open(&path)?;
    let revision = first.revision();
    let pattern = PatternId::try_from(11)?;
    let analysis = first.analyze(pattern)?;
    assert_eq!(analysis.pattern(), pattern);
    assert_eq!(analysis.revision(), revision);
    assert_eq!(analysis.note_count().get(), 4);
    let a = PitchClass::try_from(9)?;
    assert_eq!(analysis.class_count(a).get(), 2);
    assert!(
        analysis
            .chord_candidates()
            .iter()
            .any(|chord| chord.root == a && chord.quality == ChordQuality::Minor)
    );
    assert!(first.analyze(PatternId::try_from(12)?).is_err());
    let next = Library::open(&path)?;
    assert!(
        Selection {
            revision: revision.to_string(),
            pattern: pattern.to_string()
        }
        .resolve(&next)
        .is_none()
    );
    assert_eq!(std::fs::read(path)?, bytes);
    let reader = Reader::new(first, Grants::Analysis);
    assert_eq!(reader.tools.list_all().len(), 2);
    let restricted = Reader::new(next, Grants::Overview);
    assert_eq!(restricted.tools.list_all().len(), 1);
    assert!(restricted.tools.get("v2_analyze_pattern").is_none());
    Ok(())
}

#[test]
fn cursor_is_scoped_to_the_originating_snapshot() -> Result<(), Error> {
    use perty_project::{
        authoring::operations::{PatternDraft, ProjectOperation},
        patterns::ClipLength,
    };
    let mut song = Song::connection_lab()?;
    for _ in 0..32 {
        song.apply(ProjectOperation::CreatePattern(PatternDraft {
            name: "Test".into(),
            description: String::new(),
            length: ClipLength::try_from(960)?,
            note_graph: None,
            notes: Vec::new(),
        }))?;
    }
    let library = Library {
        snapshot: song.core.snapshot(),
    };
    let first = library
        .overview(Overview { after: None })
        .structured_content
        .ok_or("Missing page")?;
    assert_eq!(first["patterns"].as_array().ok_or("Patterns")?.len(), 32);
    let cursor = first["next"].clone();
    assert_eq!(cursor["pattern"], first["patterns"][31]);
    let more = || -> Result<Overview, Error> {
        Ok(Overview {
            after: Some(serde_json::from_value(cursor.clone())?),
        })
    };
    let last = library
        .overview(more()?)
        .structured_content
        .ok_or("Missing page")?;
    assert_eq!(last["patterns"].as_array().ok_or("Patterns")?.len(), 1);
    assert!(last["next"].is_null());
    song.core.change_history(
        library.revision().expected(),
        perty_project::authoring::operations::HistoryDirection::Undo,
    )?;
    let changed = Library {
        snapshot: song.core.snapshot(),
    };
    assert_eq!(changed.overview(more()?).is_error, Some(true));
    Ok(())
}
