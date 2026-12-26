use super::*;

#[test]
fn paging_lists_every_control_once_within_the_limit() -> Checked {
    let mut lab = Lab::new()?;
    for (detail, all) in [(Detail::Summary, false), (Detail::Full, true)] {
        let (mut offset, mut seen) = (0, Vec::new());
        let revision = lab.revision()?;
        loop {
            let page = lab.inspect(Inspect {
                detail,
                all,
                offset,
                revision: Some(revision.clone()),
                ..Inspect::default()
            })?;
            assert!(encoded(&page) <= RESULT, "{} bytes", encoded(&page));
            for control in page["controls"].as_array().ok_or("controls")? {
                seen.push(control["target"].as_str().ok_or("target")?.to_owned());
            }
            let Some(next) = page["next_offset"].as_u64() else {
                assert_eq!(page["matched"], seen.len());
                break;
            };
            assert_eq!(page["truncated"], true);
            assert!(usize::try_from(next)? > offset);
            offset = usize::try_from(next)?;
        }
        let count = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), count);
    }
    Ok(())
}

#[test]
fn a_control_too_large_for_a_reply_is_shortened() {
    let rows: Vec<_> = (0..5000)
        .map(|i| json!({"name":format!("row \"{i}\"")}))
        .collect();
    let mut item = json!({"key":"list","items":rows,"state":{"a":1},"target":"1-1"});
    inspect::shorten(&mut item, 4000);
    assert!(encoded(&item) < 4000);
    assert_eq!(item["shortened"], true);
    assert_eq!(item["target"], "1-1");
    assert!(!item["items"].as_array().is_some_and(Vec::is_empty));
    let mut item = json!({"key":"k","state":{"text":"\"".repeat(9000)},"target":"1-1"});
    inspect::shorten(&mut item, 4000);
    assert_eq!(item, json!({"key":"k","shortened":true,"target":"1-1"}));
}

/// The control that did not fit keeps the bounds the client was told.
#[test]
fn an_omitted_control_keeps_its_old_bounds() -> Checked {
    let mut lab = Lab::new()?;
    let first = lab.inspect(Inspect::default())?;
    let next = usize::try_from(first["next_offset"].as_u64().ok_or("one page")?)?;
    let revision = lab.revision()?;
    let query = |offset| Inspect {
        offset,
        revision: Some(revision.clone()),
        ..Inspect::default()
    };
    let omitted = lab.inspect(query(next))?["controls"][0].clone();
    let target = omitted["target"].as_str().ok_or("target")?;
    lab.ui.set_viewport(Viewport::new(1300., 830., 1.)?)?;
    let bounds = |lab: &Lab| {
        let (_, seen) = lab.owner.issued.resolve(&lab.ui, target)?;
        Ok::<_, Refusal>(seen.bounds)
    };
    let told = bounds(&lab).map_err(|r| r.message)?;
    let page = lab.inspect(Inspect::default())?;
    let shown = page["controls"].as_array().ok_or("controls")?;
    assert!(shown.iter().all(|control| control["target"] != target));
    assert_eq!(bounds(&lab).map_err(|r| r.message)?, told);
    Ok(())
}

#[test]
fn a_reply_after_long_text_fits_and_keeps_its_target() -> Checked {
    let mut lab = Lab::new()?;
    let views = lab.control("views")?;
    let tabs = views["items"].as_array().ok_or("tabs")?;
    let samples = tabs.iter().find(|tab| tab["name"] == "Samples");
    let at = samples.ok_or("Samples")?["at"].clone();
    let views = views["target"].as_str().ok_or("target")?;
    lab.input(views, json!([{"do":"click","at":at}]))?;
    let import = lab.target("import")?;
    lab.input(&import, json!([{"do":"click"}]))?;
    let field = lab.target("wav-path")?;
    lab.input(&field, json!([{"do":"click"}]))?;
    let part = json!({"do":"text","text":"\"".repeat(256)});
    let reply = lab.input(&field, vec![part; 64].into())?;
    assert!(encoded(&reply) <= RESULT, "{}", encoded(&reply));
    assert!(reply["revision"].is_string() && reply["held"].is_array());
    assert_eq!(reply["focused"]["target"], field);
    Ok(())
}

#[test]
fn a_long_cause_keeps_its_code() {
    let refusal = Refusal {
        code: Code::InputFailed,
        message: "\"".repeat(50_000),
        details: Some(json!({"completed_steps":3})),
    };
    let size = serde_json::to_string(&refusal.result()).map_or(usize::MAX, |s| s.len());
    assert!(size < RESULT, "{size}");
}

#[test]
fn a_later_page_needs_the_revision_of_the_first() -> Checked {
    let mut lab = Lab::new()?;
    for revision in [None, Some("another".to_owned())] {
        let (reply, answer) = sync_channel(1);
        let request = Inspect {
            offset: 1,
            revision,
            ..Inspect::default()
        };
        lab.owner.run(&mut lab.ui, Command::Inspect(request, reply));
        assert_eq!(answer.try_recv()?.unwrap_err().code, Code::StaleRevision);
    }
    Ok(())
}

#[test]
fn a_chord_that_replaces_another_gets_its_own_time() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    lab.input(&editor, json!([{"do":"key","code":"KeyZ","press":"down"}]))?;
    let (first, _) = lab.timer.try_recv()?;
    let more = json!([{"do":"key","code":"KeyC","press":"down"}]);
    lab.input(&editor, more)?;
    assert!(lab.timer.try_recv().is_err(), "the same hold goes on");
    let replace = json!([
        {"do":"key","code":"KeyZ","press":"up"},
        {"do":"key","code":"KeyC","press":"up"},
        {"do":"key","code":"KeyX","press":"down"},
    ]);
    lab.input(&editor, replace)?;
    let (second, _) = lab.timer.try_recv()?;
    assert_ne!(first, second);
    lab.owner.run(&mut lab.ui, Command::Expire(first));
    assert_eq!(lab.owner.held.len(), 1);
    lab.owner.run(&mut lab.ui, Command::Expire(second));
    assert!(lab.owner.held.is_empty());
    Ok(())
}

#[test]
fn text_follows_the_toolkits_rule_for_modifiers() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let palette = json!([{"do":"key","code":"KeyP","with":{"control":true,"shift":true}}]);
    lab.input(&editor, palette)?;
    let search = lab.target("search")?;
    let keys = json!([
        {"do":"key","code":"KeyQ","logical":"@","with":{"control":true,"alt":true}},
        {"do":"key","code":"KeyJ","logical":"\u{7}"},
        {"do":"key","code":"KeyJ"},
    ]);
    lab.input(&search, keys)?;
    assert_eq!(lab.control("search")?["value"], "@j");
    Ok(())
}

#[test]
fn activity_paging_preserves_escaped_messages_and_rejects_bad_offsets() -> Checked {
    use crate::console::{Console, Level, Source};
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    let text = format!("{}🎹{}", "\\".repeat(3071), "\"".repeat(900));
    for _ in 0..2 {
        console.record(Source::Audio, Level::Warning, &text);
    }
    let snapshot = activity::Snapshot::new(console.entries()?);
    console.record(Source::Project, Level::Info, "Newer");
    let mut offset = 0;
    let mut messages = Vec::new();
    let mut current = String::new();
    loop {
        let page = snapshot.page(offset).map_err(|r| r.message)?;
        assert!(encoded(&page) <= RESULT);
        for row in page["entries"].as_array().ok_or("entries")? {
            current.push_str(row["message"].as_str().ok_or("message")?);
            if row["continued"] == false {
                messages.push(std::mem::take(&mut current));
            }
        }
        let Some(next) = page["next_offset"].as_u64() else {
            break;
        };
        assert_eq!(page["truncated"], true);
        let next = usize::try_from(next)?;
        assert!(next > offset);
        offset = next;
    }
    assert!(offset > 0);
    assert_eq!(messages, [text.clone(), text]);
    assert_eq!(
        snapshot.page(usize::MAX).unwrap_err().code,
        Code::InvalidRequest
    );
    for bad in [
        json!({"offset":-1}),
        json!({"unknown":1}),
        json!({"offset":null}),
    ] {
        assert!(serde_json::from_value::<request::Activity>(bad).is_err());
    }
    Ok(())
}
