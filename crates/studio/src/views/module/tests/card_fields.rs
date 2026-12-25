use super::*;

#[test]
fn every_registered_field_has_one_place_on_its_card() -> Result<(), Error> {
    let mut covered = 0;
    for (variant, configuration) in cases() {
        let fields = fields(variant, &configuration)?;
        let paths: BTreeSet<_> = fields.iter().map(|f| f.path.as_str()).collect();
        let expected: BTreeSet<_> = parameter_domains::fields(variant).map(|d| d.path).collect();
        assert_eq!(paths, expected, "{variant}");
        let plan = plan::plan(&fields);
        let tables = plan
            .sections
            .iter()
            .flat_map(|section| &section.tables)
            .flat_map(|t| t.rows.iter().flatten().flatten());
        let mut placed: Vec<usize> = plan
            .sections
            .iter()
            .flat_map(|s| [&s.choices, &s.numbers, &s.switches, &s.references])
            .flatten()
            .chain(tables)
            .copied()
            .collect();
        placed.sort_unstable();
        assert_eq!(placed, (0..fields.len()).collect::<Vec<_>>(), "{variant}");
        covered += fields.len();
    }
    assert_eq!(covered, REGISTER.len());
    Ok(())
}

/// The register decides the control. Only references are typed as tokens.
#[test]
fn controls_follow_the_registers_types_travel_and_defaults() -> Result<(), Error> {
    for (variant, configuration) in cases() {
        for field in fields(variant, &configuration)? {
            let domain = parameter_domains::field(variant, &field.path).ok_or("domain")?;
            let at = format!("{variant}{}", field.path);
            match &field.kind {
                Kind::Dial(travel) => {
                    let low = domain.to_native(domain.minimum.ok_or("low")? as f64) as f32;
                    assert_eq!(travel.minimum, low, "{at}");
                }
                Kind::Step { minimum, maximum } => assert_eq!(
                    (Some(*minimum), Some(*maximum)),
                    (domain.minimum, domain.maximum),
                    "{at}"
                ),
                Kind::Switch => assert_eq!(domain.authored_type, "bool", "{at}"),
                Kind::Choice { options, .. } => assert!(options.len() > 1, "{at}"),
                Kind::Reference(_) => assert_eq!(domain.minimum, None, "{at}"),
            }
            match domain.default_value {
                Some(token) => {
                    assert_eq!(field.reset, serde_json::from_str::<Value>(token)?, "{at}")
                }
                None => assert_eq!(at, "sampler/map"),
            }
            for text in [&field.label, &field.caption] {
                assert!(!text.contains('_'), "{at}: {text}");
                assert!(text.starts_with(|c: char| c.is_uppercase()), "{at}: {text}");
            }
            assert!(!field.readout.unit.contains("native"), "{at}");
        }
    }
    Ok(())
}

#[test]
fn fields_keep_their_declared_or_authored_order() -> Result<(), Error> {
    for (variant, expected) in [
        (
            "envelope",
            &["/attack", "/decay", "/sustain", "/release"][..],
        ),
        ("filter", &["/model", "/mode", "/cutoff", "/resonance"][..]),
        (
            "mseg",
            &[
                "/segments/0/time",
                "/segments/0/level",
                "/segments/0/curve",
                "/segments/1/time",
            ][..],
        ),
    ] {
        let fields = fields(variant, &configuration(variant)?)?;
        let paths: Vec<_> = fields.iter().map(|f| f.path.as_str()).collect();
        let found: Vec<_> = paths
            .iter()
            .filter(|p| expected.contains(p))
            .copied()
            .collect();
        let mut sorted_expected = expected.to_vec();
        if variant == "mseg" {
            // Columns follow the register within a row; rows stay together.
            let row = |p: &str| p.split('/').nth(2).map(str::to_owned);
            assert!(found.windows(2).all(|w| row(w[0]) <= row(w[1])));
            continue;
        }
        sorted_expected.truncate(found.len());
        assert_eq!(found, sorted_expected, "{variant}");
    }
    Ok(())
}

/// Advanced groups fold away until they hold something other than defaults.
#[test]
fn advanced_groups_open_when_they_hold_a_change() -> Result<(), Error> {
    let defaults = configuration("oscillator")?;
    let mut detuned = defaults.clone();
    detuned["unison_voices"] = json!(3);
    for (configuration, open) in [(defaults, false), (detuned, true)] {
        let (song, node) = document("oscillator", &configuration)?;
        let mut mounted = mount(&song, &node)?;
        let content = mounted
            .ui
            .find_descendant(&mounted.root, "content")?
            .ok_or("content")?;
        for (group, expected) in [("group-1", open), ("group-2", false)] {
            let section = mounted.ui.find(&content, &[group])?.ok_or(group)?;
            let shown = Driver::new(&mut mounted.ui)
                .semantics(&section)
                .map_err(|e| e.to_string())?;
            assert_eq!(shown.expanded, Some(expected), "{group}");
        }
    }
    Ok(())
}

#[test]
fn long_tables_start_closed() -> Result<(), Error> {
    for (variant, title, open) in [
        ("mseg", "table-segments", false),
        ("sid_oscillator", "table-steps", false),
        ("mod_matrix", "table-slots", false),
    ] {
        let (song, node) = document(variant, &configuration(variant)?)?;
        let mounted = mount(&song, &node)?;
        let table = mounted
            .ui
            .find_descendant(&mounted.root, title)?
            .ok_or(title)?;
        let shown = Driver::new(&mut { mounted.ui })
            .semantics(&table)
            .map_err(|e| e.to_string())?;
        assert_eq!(shown.expanded, Some(open), "{variant}");
    }
    Ok(())
}

#[test]
fn a_table_opens_and_edits_its_rows() -> Result<(), Error> {
    let (song, node) = document("mseg", &configuration("mseg")?)?;
    let mut mounted = mount(&song, &node)?;
    let table = mounted
        .ui
        .find_descendant(&mounted.root, "table-segments")?
        .ok_or("table")?;
    mounted.ui.focus(&table)?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    mounted.enter("content", "segments-3-level", "41.5")?;
    assert_eq!(read_back(&song, &node, "/segments/3/level")?, 0.415);
    assert_eq!(
        mounted.text("tree", "segments-3-level")?,
        Some(SemanticValue::Text("41.5".into()))
    );
    // The first row is segment 0, as the loop and sustain fields count.
    let first = mounted
        .ui
        .find_descendant(&table, "row-0")?
        .ok_or("row number")?;
    assert_eq!(
        Driver::new(&mut mounted.ui)
            .semantics(&first)
            .map_err(|e| e.to_string())?
            .name
            .as_deref(),
        Some("0")
    );
    Ok(())
}

/// A Script declaration may fix its value with an empty range and leave its
/// label blank. Each parameter is its own control: the number in its address
/// is an identity, not a row.
#[test]
fn unusual_script_declarations_mount_as_separate_controls() -> Result<(), Error> {
    use crate::scripting::script_tests::{DEPTH, OFFSET, Project, key};
    let text = format!(
        "{DEPTH}\n{OFFSET}\nparam fixed = 1 [1, 1] \"  \"\nsrc cut = flt-1.cutoff\nout1 = cut * depth + offset + fixed"
    );
    let project = Project::with(text)?;
    let script = project.script(project.script)?;
    let id = |name: &str| -> Result<u16, Error> {
        Ok(script
            .parameters()
            .get(&key(name)?)
            .ok_or("parameter")?
            .as_u16())
    };
    let node = GraphNode {
        id: project.script,
        description: "YAMS Script".into(),
        definition: project.definition(project.script)?,
    };
    let fields: Vec<_> = field::read(ParameterOwner::Script {
        definition: &script,
        hosted: false,
    })?;
    assert!(fields.iter().all(|field| field.cell().is_none()));
    // A dial's tooltip gives the travel the program declares; a fixed value has none.
    let hint = |label: &str| -> Result<String, Error> {
        Ok(fields
            .iter()
            .find(|field| field.label == label)
            .ok_or(label.to_owned())?
            .hint
            .clone())
    };
    assert!(
        hint("Depth")?.ends_with("\nTravel: 0–1"),
        "{}",
        hint("Depth")?
    );
    assert!(
        hint("Offset")?.ends_with("\nTravel: -1–1"),
        "{}",
        hint("Offset")?
    );
    assert!(!hint("Fixed")?.contains("Travel"));
    assert!(
        plan::plan(&fields)
            .sections
            .iter()
            .all(|s| s.tables.is_empty())
    );
    let song = Rc::new(RefCell::new(project.song));
    let mut mounted = mount(&song, &node)?;
    for name in ["depth", "offset"] {
        let cell = format!("parameters-{}", id(name)?);
        mounted.part("content", &cell, "value")?;
    }
    let fixed = format!("reference-parameters-{}", id("fixed")?);
    let caption = mounted.part("content", &fixed, "caption")?;
    assert_eq!(
        Driver::new(&mut mounted.ui)
            .semantics(&caption)
            .map_err(|e| e.to_string())?
            .name
            .as_deref(),
        Some("Fixed")
    );
    Ok(())
}
