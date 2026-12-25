//! Rebuild each synthetic project from V2 data before mounting any controls.
use super::*;
use pert_ui::ThemeMode;
use perty_project::authoring::presentation;
use std::path::Path;

struct Fixture {
    song: Rc<RefCell<Song>>,
    node: GraphNode,
}

fn fixture(variant: &str, configuration: &Value) -> Result<Fixture, Error> {
    let (song, node) = match variant {
        "sampler" => {
            let (candidate, assets) = sample_map_fixture::fixture();
            let node = candidate
                .master
                .effects
                .nodes
                .iter()
                .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
                .ok_or("Sampler fixture")?
                .clone();
            let song = Song::from_document(crate::document::open_core(candidate, assets)?)?;
            (Rc::new(RefCell::new(song)), node)
        }
        "mod_matrix" => routed_matrix()?,
        "script" => {
            use crate::scripting::script_tests::{DEPTH, OFFSET, Project};
            let project = Project::with(format!(
                "{DEPTH}\n{OFFSET}\nsrc cut = flt-1.cutoff\nout1 = cut * depth + offset"
            ))?;
            let node = GraphNode {
                id: project.script,
                description: "YAMS Script".into(),
                definition: project.definition(project.script)?,
            };
            (Rc::new(RefCell::new(project.song)), node)
        }
        _ => document(variant, configuration)?,
    };
    Ok(Fixture { song, node })
}

fn fixtures() -> impl Iterator<Item = (&'static str, Value)> {
    cases().into_iter().chain([("script", Value::Null)])
}

#[test]
fn projects_repeat_with_fresh_open_instances() -> Result<(), Error> {
    let mut variants = BTreeSet::new();
    for (variant, config) in fixtures() {
        assert!(variants.insert(variant), "{variant}");
        let a = fixture(variant, &config)?;
        let b = fixture(variant, &config)?;
        let left = a.song.borrow().core.snapshot();
        let right = b.song.borrow().core.snapshot();
        assert_ne!(left.revision().instance(), right.revision().instance());
        assert!(left.document() == right.document(), "{variant}");
        assert_eq!(a.node, b.node, "{variant}");
        assert!(
            a.song
                .borrow()
                .parameter_nodes()?
                .iter()
                .any(|(_, id, name)| *id == a.node.id && name == variant),
            "{variant}"
        );
        assert!(presentation::module(variant).is_some(), "{variant}");
        let rows = parameters(&a)?;
        assert_eq!(rows, parameters(&b)?, "{variant}");
        assert!(!rows.is_empty(), "{variant}");
        if variant == "lfo" {
            let phase = rows
                .iter()
                .find(|row| row["path"] == "/phase")
                .ok_or("Missing LFO phase")?;
            assert_eq!(phase["travel"], "0 ≤ x < 360");
        }
        assert_eq!(
            a.song.borrow().parameters(a.node.id)?,
            b.song.borrow().parameters(b.node.id)?,
            "{variant}"
        );
    }
    assert!(
        REGISTER
            .iter()
            .all(|domain| variants.contains(domain.variant))
    );
    eprintln!("{} fixture variants", variants.len());
    Ok(())
}

fn capture(ui: &mut Runtime, target: CaptureTarget) -> Result<Capture, Error> {
    ui.set_capture_support(true);
    let pending = ui.request_capture(CaptureRequest::new(target));
    ui.flush(ui.now())?;
    CpuRenderer::new().serve_captures(ui);
    Ok(pending
        .try_reply()
        .map_err(|e| e.to_string())?
        .value
        .map_err(|e| e.to_string())?)
}

fn card(f: &Fixture, variant: &str, mode: ThemeMode) -> Result<Capture, Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 3200., 1.)?)?;
    ui.theme().set_mode(mode)?;
    let snapshot = f.song.borrow().core.snapshot();
    let graph;
    let names;
    let scope = if variant == "mod_matrix" {
        graph = &snapshot.document().data().instruments[0].patch.graph;
        names = crate::views::patch::PatchNames::new(&graph.nodes)?;
        Some(super::super::Scope {
            graph,
            names: &names,
            show: None,
            edit: None,
        })
    } else {
        None
    };
    let mut live = Live::default();
    let module = presentation::module(variant).ok_or("Missing module presentation")?;
    let shown = panel(
        &mut ui,
        &f.song,
        crate::views::module::ModuleSpec::read(&f.node)?,
        module.short_name,
        Links::default(),
        scope.as_ref(),
        &mut live,
    )?;
    let root = mount_frame(&mut ui, variant, module.short_name, shown.content)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let id = ui.find_descendant(&root, "card")?.ok_or("Missing card")?;
    let target = CaptureTarget::Component(ui.inspection_id(&id)?);
    let image = capture(&mut ui, target)?;
    if image.clipped {
        return Err(format!("Clipped card {variant}").into());
    }
    assert_eq!(
        f.song.borrow().core.snapshot().revision(),
        snapshot.revision()
    );
    Ok(image)
}

fn lab(width: f32, height: f32, zoom: f64, mode: ThemeMode) -> Result<(Runtime, WidgetId), Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(width, height, 1.)?)?;
    ui.ui_settings().set_zoom(pert_ui::UiZoom::new(zoom)?)?;
    ui.theme().set_mode(mode)?;
    let root = crate::app::mount_workspace(&mut ui, Song::connection_lab()?)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    Ok((ui, root))
}

fn workspace(width: u16, height: u16, zoom: f64, mode: ThemeMode) -> Result<Capture, Error> {
    let (mut ui, _) = lab(f32::from(width), f32::from(height), zoom, mode)?;
    let target = CaptureTarget::window(&ui.primary_window());
    let image = capture(&mut ui, target)?;
    assert!(!image.clipped);
    assert_eq!(
        (image.image.width(), image.image.height()),
        (u32::from(width), u32::from(height))
    );
    Ok(image)
}

#[test]
fn editor_scroll_clips_content_but_preserves_the_viewport() -> Result<(), Error> {
    for (width, height, clipped) in [(640., 480., true), (1280., 820., false)] {
        let (mut ui, root) = lab(width, height, 1., ThemeMode::Dark)?;
        let viewport = ui
            .find_descendant(&root, "editor-viewport")?
            .ok_or("Missing scroll area")?;
        let editor = ui
            .find_descendant(&viewport, "editor-space")?
            .ok_or("Missing editor")?;
        let outer = ui.bounds(&viewport)?.ok_or("No viewport bounds")?;
        let inner = ui.bounds(&editor)?.ok_or("No editor bounds")?;
        assert_eq!(inner.height() > outer.height(), clipped);
        for (id, expected) in [(viewport, false), (editor, clipped)] {
            let target = CaptureTarget::Component(ui.inspection_id(&id)?);
            let image = capture(&mut ui, target)?;
            assert_eq!(image.clipped, expected, "{width} {id:?}");
            assert!(image.region[3] > 0. && image.region[3] <= outer.height());
        }
    }
    Ok(())
}

fn save(directory: &Path, key: &str, image: &Capture) -> Result<Value, Error> {
    let name = format!("{key}.png");
    std::fs::write(directory.join(&name), image.image.encode_png())?;
    Ok(json!({"src":name,"width":image.image.width(),"height":image.image.height()}))
}

// Preserve JSON token spelling and Studio's display names in the HTML.
// Browser numbers cannot represent every project integer exactly.
fn parameters(f: &Fixture) -> Result<Vec<Value>, Error> {
    let owner = match &f.node.definition {
        NodeDefinition::Script(definition) => ParameterOwner::Script {
            definition,
            hosted: false,
        },
        native => ParameterOwner::Native(native),
    };
    let fields = field::read(owner)?;
    let mut rows = Vec::new();
    for d in owner.descriptors()? {
        let field = fields
            .iter()
            .find(|field| field.path == d["path"])
            .ok_or("Missing gallery field")?;
        let native = &d["native_value"];
        let default = if d["variant"] == "sampler" && d["path"] == "/map" {
            None
        } else {
            Some(d["default_value"].to_string())
        };
        let travel = match (&d["minimum"], &d["maximum"]) {
            (Value::Number(low), Value::Number(high)) => {
                if d["upper_exclusive"] == true {
                    format!("{low} ≤ x < {high}")
                } else {
                    format!("{low} – {high}")
                }
            }
            (Value::Null, Value::Null) => match d["choices"].as_array() {
                Some(options) if !options.is_empty() => format!("{} choices", options.len()),
                _ => "Reference".to_owned(),
            },
            _ => return Err(format!("Incomplete travel for {}", field.path).into()),
        };
        rows.push(json!({
            "path":field.path,"label":field.label,"display":field.shown(native),
            "native":native.to_string(),"default":default,"unit":d["native_unit"],
            "travel":travel
        }));
    }
    Ok(rows)
}

fn render(directory: &Path) -> Result<Value, Error> {
    let mut cards = Vec::new();
    let mut windows = Vec::new();
    let themes = [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)];
    for (variant, config) in fixtures() {
        let f = fixture(variant, &config)?;
        let module = presentation::module(variant).ok_or("Module presentation")?;
        let fields = parameters(&f)?;
        let mut entry = json!({"id":variant,"name":module.name,"category":module.category.name(),"about":module.description,"fields":fields});
        for (theme, mode) in themes {
            let image = card(&f, variant, mode).map_err(|e| format!("{variant}: {e}"))?;
            entry[theme] = save(directory, &format!("{variant}-{theme}"), &image)?;
        }
        cards.push(entry);
    }
    for (w, h) in [(1920_u16, 1080_u16), (1280, 820), (900, 600)] {
        for percent in [100, 125] {
            let mut entry = json!({"width":w,"height":h,"zoom":percent});
            for (theme, mode) in themes {
                let image = workspace(w, h, f64::from(percent) / 100., mode)?;
                entry[theme] = save(directory, &format!("lab-{w}-{percent}-{theme}"), &image)?;
            }
            windows.push(entry);
        }
    }
    Ok(json!({"cards":cards,"windows":windows}))
}

#[test]
#[ignore = "writes the gallery to a new directory under STUDIO_GALLERY"]
fn export() -> Result<(), Error> {
    let dir = tempfile::Builder::new()
        .prefix("studio-gallery-")
        .tempdir_in(std::env::var("STUDIO_GALLERY")?)?;
    let data = render(dir.path())?;
    std::fs::write(
        dir.path().join("gallery.json"),
        serde_json::to_vec_pretty(&data)?,
    )?;
    let payload = serde_json::to_string(&data)?.replace('<', "\\u003c");
    let page = include_str!("gallery/index.html").replacen("GALLERY_DATA", &payload, 1);
    std::fs::write(dir.path().join("index.html"), page)?;
    eprintln!("Gallery in {}", dir.keep().display());
    Ok(())
}

#[test]
fn fresh_card_and_workspace_captures_repeat() -> Result<(), Error> {
    for variant in ["oscillator", "mod_matrix", "sampler", "script"] {
        let config = fixtures()
            .find(|(name, _)| *name == variant)
            .ok_or("Missing fixture")?
            .1;
        let render = |mode| card(&fixture(variant, &config)?, variant, mode);
        let dark = render(ThemeMode::Dark)?;
        let repeat = render(ThemeMode::Dark)?;
        assert_eq!(dark.region, repeat.region);
        assert!(dark.image == repeat.image, "{variant}");
        assert!(dark.image != render(ThemeMode::Light)?.image, "{variant}");
    }
    let small = || workspace(640, 480, 1.25, ThemeMode::Dark);
    let first = small()?;
    assert_eq!((first.image.width(), first.image.height()), (640, 480));
    assert!(first.image == small()?.image);
    Ok(())
}

#[test]
fn card_and_inspector_share_parameter_addresses_and_ports() -> Result<(), Error> {
    use crate::views::module::ModuleSpec;
    let icons = crate::icons::Icons::register(&crate::test_runtime())?;
    for (variant, config) in fixtures() {
        let fixture = fixture(variant, &config)?;
        let spec = ModuleSpec::read(&fixture.node)?;
        assert_eq!(spec.kind.variant(), variant);
        let info = spec.kind.info.ok_or("Missing module type")?;
        let chrome = spec.kind.chrome(&icons, info.short_name, None);
        assert_eq!(chrome.category, Some(info.category));
        assert!(chrome.about.contains(info.description));

        let sockets = spec.kind.sockets()?;
        let declared = presentation::ports(variant);
        assert_eq!(sockets.len(), declared.len());
        assert_eq!(spec.kind.port_details().is_some(), !declared.is_empty());
        for (socket, port) in sockets.iter().zip(declared) {
            let shown = socket.shown(1);
            assert_eq!(shown.port.direction, port.direction);
            assert_eq!(shown.port.signal, port.signal.into());
            assert_eq!(shown.label, port.short_name);
            assert!(shown.help.contains(port.description));
        }

        let mut ui = crate::test_runtime();
        let mut live = Live::default();
        let card = panel(
            &mut ui,
            &fixture.song,
            spec,
            info.short_name,
            Links::default(),
            None,
            &mut live,
        )?;
        let details = ModuleSpec::read(&fixture.node)?.field_details();
        assert_eq!(details.len(), card.fields.len(), "{variant}");
        let root = ui.mount_tree(Column::new(details).key("fields"))?;
        for (path, _) in card.fields {
            let key = format!("field-{}/{path}", fixture.node.id.as_u64());
            assert!(
                ui.find_descendant(&root, &key)?.is_some(),
                "{variant} {key}"
            );
        }
    }
    Ok(())
}
