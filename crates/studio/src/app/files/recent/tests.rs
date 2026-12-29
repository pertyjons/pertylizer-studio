use super::*;
type TestResult = Result<(), Box<dyn std::error::Error>>;

fn summary(name: &str) -> Summary {
    Summary {
        name: name.into(),
        author: "Someone".into(),
        description: String::new(),
        tracks: ItemCount(2),
        patterns: ItemCount(3),
        instruments: ItemCount(1),
    }
}

fn titles(recent: &Recent) -> Result<Vec<String>, RuntimeError> {
    Ok(recent
        .projects()
        .get()?
        .iter()
        .map(Project::title)
        .collect())
}

#[test]
fn two_studios_share_one_list_with_the_latest_first() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("settings/recent.json");
    let ui = crate::test_runtime();
    let open = || -> Result<_, RuntimeError> {
        let recent = Recent::new(&ui, Console::new(&ui));
        recent.load(file.clone())?;
        Ok(recent)
    };
    let (one, two) = (open()?, open()?);
    assert!(!file.exists(), "reading must not create the file");
    let path = |name: &str| dir.path().join(format!("{name}.ptz.zip"));
    one.record(path("A"), summary("a"))?;
    two.record(path("B"), summary("b"))?;
    one.record(path("C"), summary("c"))?;
    one.record(path("A"), summary("renamed"))?;
    assert_eq!(titles(&one)?, ["A", "C", "B"]);
    let next = open()?;
    assert_eq!(next.projects().get()?, one.projects().get()?);
    assert_eq!(next.projects().get()?[0].summary.name, "renamed");
    next.forget(&path("C"))?;
    assert_eq!(titles(&open()?)?, ["A", "B"]);
    assert_eq!(titles(&two)?, ["B", "A"], "read before the others wrote");
    two.refresh()?;
    assert_eq!(titles(&two)?, ["A", "B"]);
    Ok(())
}

#[test]
fn the_list_and_its_descriptions_stay_short() -> TestResult {
    let ui = crate::test_runtime();
    let recent = Recent::new(&ui, Console::new(&ui));
    for number in 0..LIMIT + 3 {
        let mut summary = summary("long");
        summary.description = "å".repeat(DESCRIPTION + 1);
        recent.record(format!("/songs/{number}.ptz.zip").into(), summary)?;
    }
    let projects = recent.projects().get()?;
    assert_eq!(projects.len(), LIMIT);
    assert_eq!(projects[0].title(), (LIMIT + 2).to_string());
    let description = &projects[0].summary.description;
    assert_eq!(description.chars().count(), DESCRIPTION + 1);
    assert!(description.ends_with("å…"));
    Ok(())
}

#[test]
fn an_invalid_file_is_left_alone_and_the_list_lasts_for_the_session() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let ui = crate::test_runtime();
    let valid = serde_json::json!({"version": "1", "projects": [{
        "path": "/songs/A.ptz.zip",
        "used": 5,
        "summary": {"name": "a", "author": "", "description": "", "tracks": 1,
            "patterns": 1, "instruments": 1},
    }]});
    std::fs::write(&file, serde_json::to_vec(&valid)?)?;
    assert_eq!(read(&file)?.len(), 1);
    let mut invalid = Vec::new();
    let mut broken = |pointer: &str, field: &str, value: Option<serde_json::Value>| -> TestResult {
        let mut bad = valid.clone();
        let object = bad.pointer_mut(pointer).and_then(|v| v.as_object_mut());
        let object = object.ok_or("object")?;
        match value {
            Some(value) => object.insert(field.into(), value),
            None => object.remove(field),
        };
        invalid.push(bad);
        Ok(())
    };
    for (pointer, field) in [
        ("", "version"),
        ("", "projects"),
        ("/projects/0", "path"),
        ("/projects/0", "used"),
        ("/projects/0", "summary"),
        ("/projects/0/summary", "name"),
        ("/projects/0/summary", "author"),
        ("/projects/0/summary", "description"),
        ("/projects/0/summary", "tracks"),
        ("/projects/0/summary", "patterns"),
        ("/projects/0/summary", "instruments"),
    ] {
        broken(pointer, field, None)?;
    }
    for pointer in ["", "/projects/0", "/projects/0/summary"] {
        broken(pointer, "extra", Some(true.into()))?;
    }
    broken("", "version", Some("2".into()))?;
    broken("/projects/0", "path", Some("A.ptz.zip".into()))?;
    broken("/projects/0", "path", Some("/".into()))?;
    broken("/projects/0", "used", Some((-1).into()))?;
    broken("/projects/0", "used", Some(u64::MAX.into()))?;
    broken("/projects/0/summary", "tracks", Some((-1).into()))?;
    let twice = [&valid["projects"][0], &valid["projects"][0]];
    broken("", "projects", Some(serde_json::json!(twice)))?;
    for bad in invalid {
        let bytes = serde_json::to_vec(&bad)?;
        std::fs::write(&file, &bytes)?;
        let recent = Recent::new(&ui, Console::new(&ui));
        recent.load(file.clone())?;
        recent.record("/songs/B.ptz.zip".into(), summary("b"))?;
        assert_eq!(titles(&recent)?, ["B"], "{bad}");
        assert_eq!(std::fs::read(&file)?, bytes, "{bad}");
    }
    Ok(())
}

#[test]
fn studios_that_write_at_once_keep_every_project() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        let writers: Vec<_> = (0..4)
            .map(|studio| {
                let (file, start) = (&file, &start);
                scope.spawn(move || {
                    start.wait();
                    (0..5).try_for_each(|number| {
                        let path = format!("/songs/{studio}-{number}.ptz.zip").into();
                        let summary = summary("song");
                        let used = Moment(number);
                        let edit = Edit::Record(Project {
                            path,
                            used,
                            summary,
                        });
                        publish(file, &[edit])
                            .map(|_| ())
                            .map_err(|fault| match fault {
                                Fault::Unusable(error) | Fault::Unsaved(error) => error.to_string(),
                            })
                    })
                })
            })
            .collect();
        for writer in writers {
            writer.join().map_err(|_| "a writer panicked")??;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })?;
    assert_eq!(read(&file)?.len(), 20);
    Ok(())
}

#[test]
fn a_change_that_could_not_be_saved_is_saved_with_the_next() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let ui = crate::test_runtime();
    let recent = Recent::new(&ui, Console::new(&ui));
    recent.load(file.clone())?;
    recent.record("/songs/A.ptz.zip".into(), summary("a"))?;
    let other = lock(&file)?;
    recent.record("/songs/B.ptz.zip".into(), summary("b"))?;
    recent.forget(Path::new("/songs/A.ptz.zip"))?;
    assert_eq!(titles(&recent)?, ["B"]);
    recent.refresh()?;
    assert_eq!(titles(&recent)?, ["B"]);
    let held: Vec<_> = read(&file)?.iter().map(Project::title).collect();
    assert_eq!(held, ["A"]);
    drop(other);
    recent.record("/songs/C.ptz.zip".into(), summary("c"))?;
    assert_eq!(titles(&recent)?, ["C", "B"]);
    assert_eq!(read(&file)?, recent.projects().get()?);
    Ok(())
}

#[test]
fn reading_a_longer_list_does_not_shorten_the_file() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let projects = (0..LIMIT + 5).map(|number| Project {
        path: format!("/songs/{number}.ptz.zip").into(),
        used: Moment(1),
        summary: summary("song"),
    });
    let contents = File::V1 {
        projects: projects.collect(),
    };
    let bytes = serde_json::to_vec(&contents)?;
    std::fs::write(&file, &bytes)?;
    let ui = crate::test_runtime();
    let recent = Recent::new(&ui, Console::new(&ui));
    recent.load(file.clone())?;
    recent.refresh()?;
    assert_eq!(recent.projects().get()?.len(), LIMIT);
    assert_eq!(std::fs::read(&file)?, bytes);
    recent.forget(Path::new("/songs/none.ptz.zip"))?;
    assert_eq!(read(&file)?.len(), LIMIT);
    Ok(())
}

#[test]
fn a_late_change_gives_way_to_what_another_studio_did_since() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let ui = crate::test_runtime();
    let open = || -> Result<_, RuntimeError> {
        let recent = Recent::new(&ui, Console::new(&ui));
        recent.load(file.clone())?;
        Ok(recent)
    };
    let (one, two) = (open()?, open()?);
    let path = |name: &str| PathBuf::from(format!("/songs/{name}.ptz.zip"));
    two.record(path("B"), summary("b"))?;
    one.refresh()?;
    let busy = lock(&file)?;
    one.record(path("A"), summary("old"))?;
    one.forget(&path("B"))?;
    drop(busy);
    two.record(path("A"), summary("new"))?;
    two.record(path("B"), summary("again"))?;
    one.record(path("C"), summary("c"))?;
    assert_eq!(titles(&one)?, ["C", "B", "A"]);
    let projects = one.projects().get()?;
    assert_eq!(projects[1].summary.name, "again");
    assert_eq!(projects[2].summary.name, "new");
    Ok(())
}

#[test]
fn a_new_change_is_later_than_one_removed_with_it() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    let project = |name: &str, used| Project {
        path: format!("/songs/{name}.ptz.zip").into(),
        used: Moment(used),
        summary: summary(name),
    };
    let ahead = u64::MAX / 2;
    let fault = |fault| match fault {
        Fault::Unusable(error) | Fault::Unsaved(error) => error,
    };
    publish(&file, &[Edit::Record(project("A", ahead))]).map_err(fault)?;
    let forget = Edit::Forget(project("A", 0).path, Moment(ahead + 1));
    let edits = [forget, Edit::Record(project("B", 1))];
    let projects = publish(&file, &edits).map_err(fault)?;
    assert_eq!(projects.len(), 1);
    assert!(projects[0].used > Moment(ahead));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn links_to_nothing_and_pipes_are_left_alone() -> TestResult {
    let ui = crate::test_runtime();
    let pipe = |path: &Path| {
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mkfifoat(rustix::fs::CWD, path, mode)
    };
    for name in ["recent.json", "recent.lock"] {
        let dir = tempfile::tempdir()?;
        pipe(&dir.path().join(name))?;
        let recent = Recent::new(&ui, Console::new(&ui));
        recent.load(dir.path().join("recent.json"))?;
        recent.record("/songs/A.ptz.zip".into(), summary("a"))?;
        assert_eq!(titles(&recent)?, ["A"], "{name}");
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("recent.json");
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), &file)?;
    let recent = Recent::new(&ui, Console::new(&ui));
    recent.load(file.clone())?;
    recent.record("/songs/A.ptz.zip".into(), summary("a"))?;
    assert!(std::fs::symlink_metadata(&file)?.is_symlink());
    Ok(())
}
