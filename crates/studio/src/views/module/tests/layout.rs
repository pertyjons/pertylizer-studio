use super::*;

/// A card's cells share one width, never narrower than the cell, and nothing
/// on a card reaches past its edge. A card that other content widens shares
/// the width between its columns.
#[test]
fn cards_line_up_and_contain_their_controls() -> Result<(), Error> {
    fn visit(
        ui: &Runtime,
        id: &WidgetId,
        right: f32,
        widths: &mut BTreeSet<i32>,
    ) -> Result<(), Error> {
        for child in ui.children(id)? {
            let Some(bounds) = ui.bounds(&child)? else {
                continue;
            };
            let key = ui.key(&child)?;
            assert!(bounds.x() + bounds.width() <= right + 0.01, "{key}");
            if ui.key(id)? == "numbers" {
                widths.insert(bounds.width().round() as i32);
            }
            if ["fields", "numbers", "choices", "switches"].contains(&key)
                || key.starts_with("group-")
            {
                visit(ui, &child, right, widths)?;
            }
        }
        Ok(())
    }
    let mut narrowest = BTreeSet::new();
    for (variant, configuration) in cases() {
        if variant == "sampler" {
            continue;
        }
        let (song, node) = document(variant, &configuration)?;
        let Mounted { ui, root, _live } = mount(&song, &node)?;
        let content = ui.find_descendant(&root, "content")?.ok_or("content")?;
        let edge = ui.bounds(&content)?.ok_or("content bounds")?;
        let mut widths = BTreeSet::new();
        visit(&ui, &content, edge.x() + edge.width(), &mut widths)?;
        assert!(widths.len() <= 1, "{variant} {widths:?}");
        narrowest.extend(widths);
    }
    // Every card's cells are the theme's cell width, or wider.
    let ui = crate::test_runtime();
    let theme = ui.theme();
    let diameter = theme
        .metrics(theme.density()?)?
        .metric(MetricRole::ControlHeight)
        + 8.0;
    assert!(diameter >= crate::components::dial_diameter(theme.density()?));
    let cell = (diameter + 46.0).round() as i32;
    assert!(
        narrowest.iter().all(|width| *width >= cell),
        "{narrowest:?}"
    );
    assert!(narrowest.contains(&cell), "{narrowest:?}");
    Ok(())
}

/// Every grid of a card keeps the card's columns one cell wide, whether or not
/// it shows a dial, and the floor follows a density change without a rebuild.
#[test]
fn every_grid_keeps_dial_wide_columns_through_a_density_change() -> Result<(), Error> {
    fn grids(ui: &Runtime, id: &WidgetId, found: &mut Vec<(String, f32)>) -> Result<(), Error> {
        for child in ui.children(id)? {
            let key = ui.key(&child)?;
            if ["choices", "numbers", "switches"].contains(&key) {
                // A grid in a closed section is hidden and has no bounds.
                if let Some(bounds) = ui.bounds(&child)? {
                    found.push((key.to_owned(), bounds.width()));
                }
            } else {
                grids(ui, &child, found)?;
            }
        }
        Ok(())
    }
    let cell = |ui: &Runtime| -> Result<f32, Error> {
        let theme = ui.theme();
        let width = theme
            .metrics(theme.density()?)?
            .metric(MetricRole::ControlHeight)
            + 8.0
            + 46.0;
        assert!(width >= crate::components::dial_diameter(theme.density()?) + 46.);
        Ok(width)
    };
    let mut dial_free = Vec::new();
    for (variant, configuration) in cases() {
        if variant == "sampler" {
            continue;
        }
        let (song, node) = document(variant, &configuration)?;
        let plan = plan::plan(&field::read(ParameterOwner::Native(&node.definition))?);
        let columns = plan.columns;
        let has_grid = plan.sections.iter().any(|section| {
            !(section.choices.is_empty()
                && section.numbers.is_empty()
                && section.switches.is_empty())
        });
        let Mounted {
            mut ui,
            root,
            _live,
        } = mount(&song, &node)?;
        let content = ui.find_descendant(&root, "content")?.ok_or("content")?;
        // Per density: the floor and the narrowest grid observed.
        let mut seen = Vec::new();
        let mut dials = false;
        for density in [Density::Standard, Density::Comfortable, Density::Compact] {
            ui.theme().set_density(density)?;
            Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
            let floor = columns as f32 * cell(&ui)?;
            let mut found = Vec::new();
            grids(&ui, &content, &mut found)?;
            // A closed section takes no width, so the floor must come from a
            // grid that stays visible.
            assert!(!found.is_empty() || !has_grid, "{variant} shows no grid");
            let Some(narrowest) = found.iter().map(|(_, width)| *width).reduce(f32::min) else {
                break;
            };
            assert!(
                narrowest >= floor - 0.01,
                "{variant} {density:?} {narrowest} < {floor}"
            );
            dials |= found.iter().any(|(key, _)| key == "numbers");
            seen.push((floor, narrowest));
        }
        // A card at its floor follows the density both ways, observed. A card
        // that other content widens may stay wider than its floor.
        if seen.len() == 3 && (seen[0].1 - seen[0].0).abs() < 0.5 {
            assert!(
                seen[1].0 > seen[0].0 && seen[2].0 < seen[0].0,
                "{variant} {seen:?}"
            );
            for (floor, narrowest) in &seen {
                assert!((narrowest - floor).abs() < 0.5, "{variant} {seen:?}");
            }
            if !dials {
                dial_free.push(variant);
            }
        }
    }
    // Cards that show no dial hold the floor by themselves.
    assert!(dial_free.contains(&"mod_matrix"), "{dial_free:?}");
    Ok(())
}

/// A caption that does not fit is cut, so every authored one must fit its cell.
#[test]
fn captions_fit_their_cells() -> Result<(), Error> {
    let mut cut = Vec::new();
    let mut measured = 0;
    for (variant, configuration) in cases() {
        if variant == "sampler" {
            continue;
        }
        let (song, node) = document(variant, &configuration)?;
        let described = field::read(ParameterOwner::Native(&node.definition))?;
        let mut mounted = mount(&song, &node)?;
        let content = mounted
            .ui
            .find_descendant(&mounted.root, "content")?
            .ok_or("content")?;
        for section in mounted.ui.children(&content)? {
            // Only a folding group reports semantics of its own.
            let folded = Driver::new(&mut mounted.ui)
                .semantics(&section)
                .is_ok_and(|semantics| semantics.expanded == Some(false));
            if folded {
                mounted.ui.focus(&section)?;
                let mut driver = Driver::new(&mut mounted.ui);
                driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
                driver.settle().map_err(|e| e.to_string())?;
            }
        }
        for field in described {
            let key = field.key().replace('/', "-");
            let Some(cell) = mounted.ui.find_descendant(&content, &key)? else {
                continue;
            };
            let Some(caption) = mounted.ui.find_descendant(&cell, "caption")? else {
                continue;
            };
            let (Some(cell), Some(shown)) =
                (mounted.ui.bounds(&cell)?, mounted.ui.bounds(&caption)?)
            else {
                continue;
            };
            measured += 1;
            // A caption given the whole cell is one that wanted more.
            if shown.width() >= cell.width() - 2.01 {
                cut.push(format!("{variant} {}", field.caption));
            }
        }
    }
    assert!(cut.is_empty(), "{cut:?}");
    // Every dial and stepper outside the tables was looked at.
    assert!(measured > 290, "{measured}");
    Ok(())
}

/// Writes every type's card to the directory named by STUDIO_SHEET.
#[test]
#[ignore = "writes images; run with STUDIO_SHEET set"]
fn contact_sheet() -> Result<(), Error> {
    let directory = std::env::var("STUDIO_SHEET")?;
    let mut sizes = String::new();
    for (variant, configuration) in cases() {
        if variant == "sampler" {
            continue;
        }
        let (song, node) = document(variant, &configuration)?;
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(700., 1400., 1.)?)?;
        if std::env::var_os("STUDIO_LIGHT").is_some() {
            ui.theme().set_mode(pert_ui::ThemeMode::Light)?;
        }
        let mut live = Live::default();
        let module = perty_project::authoring::presentation::module(variant);
        let shown = panel(
            &mut ui,
            &song,
            crate::views::module::ModuleSpec::read(&node)?,
            variant,
            Links::default(),
            None,
            &mut live,
        )?;
        let title = module.map_or(variant, |module| module.short_name);
        let root = mount_frame(&mut ui, variant, title, shown.content)?;
        Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
        let card = ui.find_descendant(&root, "card")?.ok_or("card")?;
        let bounds = ui.bounds(&card)?.ok_or("bounds")?;
        sizes += &format!("{variant} {:.0}x{:.0}\n", bounds.width(), bounds.height());
        ui.set_capture_support(true);
        let pending = ui.request_capture(CaptureRequest::new(CaptureTarget::window(
            &ui.primary_window(),
        )));
        Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
        CpuRenderer::new().serve_captures(&mut ui);
        let capture = pending
            .try_reply()
            .map_err(|e| e.to_string())?
            .value
            .map_err(|e| e.to_string())?;
        std::fs::write(
            format!("{directory}/{variant}.png"),
            capture.image.encode_png(),
        )?;
    }
    std::fs::write(format!("{directory}/sizes.txt"), sizes)?;
    Ok(())
}
