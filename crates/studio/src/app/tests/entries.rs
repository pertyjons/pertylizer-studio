//! Cards follow the lists that edits make longer and shorter.
use super::*;
use crate::song::Song;
use serde_json::json;

type Mounted = (Runtime, WidgetId);

/// An envelope with four segments (60), an empty Mod Matrix (61) and a mixer (62) with a
/// cable to its second input.
fn mounted() -> Result<Mounted, crate::document::Error> {
    let mut project = Song::fixture()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    let segments: Vec<_> = (0..16)
        .map(|slot| json!({"slot":slot,"time":0.1,"level":0.5,"curve":0.0}))
        .collect();
    let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
    for (id, definition) in [
        (
            "60",
            json!({"mseg":{"active_count":4,"sustain_segment":2,"loop_start":0,"loop_end":1,
                "loop_enabled":false,"time_scale":1.0,"segments":segments}}),
        ),
        ("61", json!({"mod_matrix":{"slots":[],"next_slot":0}})),
        (
            "62",
            json!({"mixer":{"input_levels":vec![1.0; 8],"master":1.0,"limiter_enabled":false,"mute":false}}),
        ),
    ] {
        nodes.push(json!({"id":id,"description":"","definition":definition}));
    }
    graph["edges"]
        .as_array_mut()
        .ok_or("edges")?
        .push(json!({"id":"90","from":{"node":"42","port":"out"},"to":{"node":"62","port":"in2"}}));
    project["allocation"]["high_water"] = json!("100");
    let song = Song::of(serde_json::from_str(&project.to_string())?)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(2200., 1600., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    Ok((ui, root))
}

fn part(ui: &Runtime, root: &WidgetId, path: &[&str]) -> Result<WidgetId, String> {
    path.iter().try_fold(root.clone(), |at, key| {
        let found = ui.find_descendant(&at, key).map_err(|e| e.to_string())?;
        found.ok_or_else(|| (*key).to_owned())
    })
}

/// The headings of the destinations that a row offers.
fn headings(
    ui: &mut Runtime,
    root: &WidgetId,
    row: &str,
) -> Result<Vec<String>, crate::document::Error> {
    let select = part(ui, root, &["node-61", row, "destination", "selector"])?;
    let driver = Driver::new(ui);
    let control = driver.exposed_part(&select, "control")?;
    let options = driver.exposed_part(&select, "options")?;
    ui.focus(&control)?;
    let mut driver = Driver::new(ui);
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let items = driver.semantics(&options)?.items;
    driver.key(KeyCode::Escape)?;
    driver.settle()?;
    Ok(items.into_iter().filter_map(|item| item.group).collect())
}

#[test]
fn a_new_segment_is_a_target_and_its_dial_keeps_the_focus() -> TestResult {
    let (mut ui, root) = mounted().map_err(|e| e as Box<dyn std::error::Error>)?;
    let offers = |ui: &mut Runtime, segment: &str| {
        headings(ui, &root, "route-0").map(|all| all.iter().any(|name| name.ends_with(segment)))
    };
    let failed = |e: crate::document::Error| e as Box<dyn std::error::Error>;
    assert!(offers(&mut ui, "› Segment 4").map_err(failed)?);
    assert!(!offers(&mut ui, "› Segment 5").map_err(failed)?);

    let dial = ["node-60", "active_count", "knob"];
    let before = part(&ui, &root, &dial)?;
    ui.focus(&before)?;
    let mut driver = Driver::new(&mut ui);
    driver.key(KeyCode::ArrowUp)?;
    driver.settle()?;
    let after = part(&ui, &root, &dial)?;
    assert_ne!(before, after, "the card was not built again");
    assert_eq!(ui.focused(), Some(after));
    assert!(offers(&mut ui, "› Segment 5").map_err(failed)?);
    Ok(())
}

/// The rows that the Mod Matrix shows, and the heading of each.
fn rows(ui: &mut Runtime, root: &WidgetId) -> Result<Vec<(usize, String)>, String> {
    let card = part(ui, root, &["node-61"])?;
    let mut rows = Vec::new();
    for row in 0..8 {
        if let Ok(route) = part(ui, &card, &[&format!("route-{row}")]) {
            let heading = part(ui, &route, &["heading", "text"])?;
            let read = Driver::new(ui).semantics(&heading);
            let name = read.map_err(|e| e.to_string())?.name;
            rows.push((row, name.unwrap_or_default()));
        }
    }
    Ok(rows)
}

#[test]
fn a_matrix_grows_by_its_first_choice_and_shrinks_by_remove() -> TestResult {
    let (mut ui, root) = mounted().map_err(|e| e as Box<dyn std::error::Error>)?;
    let row = |number, heading: &str| (number, heading.to_owned());
    assert_eq!(rows(&mut ui, &root)?, [row(0, "New route")]);
    // On is a choice too. It stays off on a row with nothing else.
    for (number, shown) in [
        (0, vec![row(0, "Slot 1"), row(1, "New route")]),
        (
            1,
            vec![row(0, "Slot 1"), row(1, "Slot 2"), row(2, "New route")],
        ),
    ] {
        let on = part(
            &ui,
            &root,
            &["node-61", &format!("route-{number}"), "amount", "toggle"],
        )?;
        ui.focus(&on)?;
        let mut driver = Driver::new(&mut ui);
        driver.key(KeyCode::Space)?;
        driver.settle()?;
        assert_eq!(rows(&mut ui, &root)?, shown);
    }
    let remove = part(&ui, &root, &["node-61", "route-1", "remove", "button"])?;
    ui.focus(&remove)?;
    let mut driver = Driver::new(&mut ui);
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(
        rows(&mut ui, &root)?,
        [row(0, "Slot 1"), row(2, "New route")]
    );
    Ok(())
}

/// A Script takes the place of a source. The Script editor opens with it, and closes when
/// the row goes, which waits for text that was not applied.
#[test]
fn a_row_gets_a_script_that_the_editor_edits() -> TestResult {
    let (mut ui, root) = mounted().map_err(|e| e as Box<dyn std::error::Error>)?;
    let row = |number, heading: &str| (number, heading.to_owned());
    let press = |ui: &mut Runtime, path: &[&str]| -> TestResult {
        let button = part(ui, &root, path)?;
        ui.focus(&button)?;
        let mut driver = Driver::new(ui);
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        Ok(())
    };
    let said = |ui: &mut Runtime, path: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let label = part(ui, &root, path)?;
        Ok(Driver::new(ui).semantics(&label)?.name.unwrap_or_default())
    };
    let write = |ui: &mut Runtime, text: &str| -> TestResult {
        let source = part(ui, &root, &["session", "source"])?;
        ui.focus(&source)?;
        let mut driver = Driver::new(ui);
        driver.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
        driver.type_text(text)?;
        driver.settle()?;
        Ok(())
    };
    press(&mut ui, &["node-61", "route-0", "compute", "button"])?;
    assert_eq!(
        rows(&mut ui, &root)?,
        [row(0, "Slot 1"), row(1, "New route")]
    );
    let heading = said(&mut ui, &["session", "heading"])?;
    assert!(heading.contains("· Slot 1 ·"), "{heading}");
    let status = ["node-61", "route-0", "status", "text"];
    assert_eq!(said(&mut ui, &status)?, "Choose a destination");

    write(&mut ui, "out2 = 1")?;
    let check = ["session", "status", "text"];
    let found = said(&mut ui, &check)?;
    assert!(found.starts_with("Compiles, but does not play"), "{found}");
    write(&mut ui, "param deep = 0.5\nout = gate * deep")?;
    assert!(said(&mut ui, &check)?.starts_with("Compiles · 1 parameter"));
    let remove = ["node-61", "route-0", "remove", "button"];
    press(&mut ui, &remove)?;
    assert_eq!(rows(&mut ui, &root)?.len(), 2, "the text is not applied");
    press(&mut ui, &["node-61", "route-1", "compute", "button"])?;
    assert_eq!(rows(&mut ui, &root)?.len(), 3);
    assert!(said(&mut ui, &["session", "heading"])?.contains("· Slot 1 ·"));
    assert!(said(&mut ui, &["feedback"])?.starts_with("Apply or revert"));
    press(&mut ui, &["session", "apply"])?;
    assert_eq!(said(&mut ui, &["feedback"])?, "Applied.");

    press(&mut ui, &remove)?;
    assert_eq!(
        rows(&mut ui, &root)?,
        [row(1, "Slot 2"), row(2, "New route")]
    );
    assert!(part(&ui, &root, &["session", "source"]).is_err());
    Ok(())
}

#[test]
fn a_mixer_shows_the_inputs_in_use_and_one_free() -> TestResult {
    let (ui, root) = mounted().map_err(|e| e as Box<dyn std::error::Error>)?;
    let bank = part(&ui, &root, &["node-62", "faders"])?;
    let mut shown = Vec::new();
    for strip in 0..=8 {
        if ui
            .find_descendant(&bank, &format!("strip-{strip}"))?
            .is_some()
        {
            shown.push(strip);
        }
    }
    assert_eq!(shown, [0, 1, 8]);
    Ok(())
}
