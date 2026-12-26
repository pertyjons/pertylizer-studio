//! `--mcp-ui` through the actual binary and inherited pipes.
//!
//! The window tests need a desktop session, so they are ignored by default:
//! `cargo test -p pertylizer-studio --test ui_mcp -- --ignored --test-threads 1`
#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

const LABS: [&str; 7] = [
    "--connection-lab",
    "--phrase-lab",
    "--tracker-lab",
    "--arrangement-lab",
    "--note-grid-lab",
    "--mod-grid-lab",
    "--note-fx-lab",
];

fn studio() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pertylizer-studio"))
}

#[test]
fn every_other_flag_combination_is_refused_before_a_window() -> Checked {
    let bait = "/nonexistent/bait.ptz.zip";
    let mut refused: Vec<Vec<&str>> = vec![
        vec![],
        vec!["--mcp-ui"],
        vec!["--tracker-lab", "--phrase-lab"],
        vec!["--tracker-lab", "--mcp"],
        vec!["--tracker-lab", "--project", bait],
        vec!["--project", bait],
        vec!["--mcp"],
        vec!["--mcp-read", "--project", bait],
        vec!["--mcp-read"],
        vec!["--capture", "x.png"],
        vec!["--render-wav", bait, "out.wav", "48000", "960"],
        vec!["--audition", bait, "1", "60", "out.wav"],
        vec!["--unknown"],
    ];
    refused.extend(LABS.map(|lab| vec![lab, lab]));
    for others in refused {
        for at in 0..=others.len() {
            let mut args = others.clone();
            args.insert(at, "--mcp-ui");
            let output = studio()
                .args(&args)
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .stdin(Stdio::null())
                .output()?;
            let text = String::from_utf8(output.stderr)?;
            assert!(!output.status.success(), "{args:?}");
            assert!(
                text.contains("Usage: pertylizer-studio --mcp-ui"),
                "{args:?}: {text}"
            );
            assert!(output.stdout.is_empty(), "{args:?}");
        }
    }
    Ok(())
}

#[test]
fn a_lab_needs_a_launcher_with_pipes() -> Checked {
    for args in [["--mcp-ui", "--tracker-lab"], ["--tracker-lab", "--mcp-ui"]] {
        let output = studio().args(args).stdin(Stdio::null()).output()?;
        let text = String::from_utf8(output.stderr)?;
        assert!(
            !output.status.success() && text.contains("anonymous pipes"),
            "{text}"
        );
    }
    Ok(())
}

struct Window {
    child: Child,
    input: Option<ChildStdin>,
    output: Option<BufReader<ChildStdout>>,
    id: u32,
    home: tempfile::TempDir,
}

impl Window {
    /// Starts Studio in a home, cache, configuration and working directory of
    /// its own, each holding a file that must stay as it is.
    fn open(lab: &str) -> Checked<Self> {
        let home = tempfile::tempdir()?;
        for name in ["home", "cache", "config", "work", "tmp"] {
            let directory = home.path().join(name);
            std::fs::create_dir(&directory)?;
            if name != "tmp" {
                std::fs::write(directory.join("bait.ptz.zip"), name)?;
                std::fs::write(directory.join("bait.wav"), name)?;
            }
        }
        let at = |name: &str| home.path().join(name);
        let mut child = studio()
            .args(["--mcp-ui", lab])
            .current_dir(at("work"))
            .env("HOME", at("home"))
            .env("XDG_CACHE_HOME", at("cache"))
            .env("XDG_CONFIG_HOME", at("config"))
            .env("TMPDIR", at("tmp"))
            // The graphics driver keeps its own cache below the cache directory.
            .env("MESA_SHADER_CACHE_DISABLE", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut window = Self {
            input: child.stdin.take(),
            output: child.stdout.take().map(BufReader::new),
            child,
            id: 0,
            home,
        };
        window.request(
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
        )?;
        window.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(window)
    }

    fn send(&mut self, message: &Value) -> Checked {
        let input = self.input.as_mut().ok_or("closed")?;
        Ok(writeln!(input, "{message}")?)
    }

    fn request(&mut self, method: &str, params: Value) -> Checked<Value> {
        self.id += 1;
        let id = self.id;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let mut line = String::new();
        self.output.as_mut().ok_or("closed")?.read_line(&mut line)?;
        assert!(line.len() <= 16 * 1024, "{} bytes", line.len());
        let reply: Value = serde_json::from_str(&line)?;
        assert_eq!(reply["id"], id);
        Ok(reply["result"].clone())
    }

    /// Returns the reply's body, and whether the tool accepted the request.
    fn call(&mut self, tool: &str, arguments: Value) -> Checked<(bool, Value)> {
        let result = self.request("tools/call", json!({"name":tool,"arguments":arguments}))?;
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| result.to_string())?;
        Ok((result["isError"] != true, serde_json::from_str(text)?))
    }

    fn accept(&mut self, tool: &str, arguments: Value) -> Checked<Value> {
        let (accepted, body) = self.call(tool, arguments)?;
        if !accepted {
            return Err(format!("{tool}: {body}").into());
        }
        Ok(body)
    }

    fn find(&mut self, query: Value) -> Checked<Value> {
        let found = self.accept("ui_inspect", query.clone())?;
        if found["matched"] != 1 {
            return Err(format!("{query}: {found}").into());
        }
        Ok(found["controls"][0].clone())
    }

    fn input(&mut self, target: &Value, steps: Value) -> Checked<Value> {
        let revision = self.accept("ui_inspect", json!({"key":"none"}))?["revision"].clone();
        self.accept(
            "ui_input",
            json!({"target":target,"revision":revision,"steps":steps}),
        )
    }

    fn click(&mut self, query: Value) -> Checked<Value> {
        let control = self.find(query)?;
        self.input(&control["target"], json!([{"do":"click"}]))
    }

    /// Clicks one row of a control that draws its own rows.
    fn row(&mut self, query: Value, name: &str) -> Checked<Value> {
        let control = self.find(query)?;
        let at = control["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["name"] == name))
            .ok_or_else(|| format!("{name}: {control}"))?["at"]
            .clone();
        self.input(&control["target"], json!([{"do":"click","at":at}]))
    }

    fn status(&mut self) -> Checked<String> {
        // The status bar comes before the labels that share its key.
        let found = self.accept("ui_inspect", json!({"key":"status","role":"label"}))?;
        let shown = found["controls"][0]["name"].as_str();
        Ok(shown.ok_or("status")?.to_owned())
    }

    /// Every file below the private directories, with its content.
    fn files(&self) -> Checked<BTreeMap<PathBuf, Vec<u8>>> {
        fn walk(at: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) -> std::io::Result<()> {
            for entry in std::fs::read_dir(at)? {
                let path = entry?.path();
                if path.is_dir() {
                    walk(&path, found)?;
                } else {
                    found.insert(path.clone(), std::fs::read(&path)?);
                }
            }
            Ok(())
        }
        let mut found = BTreeMap::new();
        walk(self.home.path(), &mut found)?;
        Ok(found)
    }

    fn running(&mut self) -> Checked<bool> {
        Ok(self.child.try_wait()?.is_none())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        drop((self.input.take(), self.output.take()));
        if self.child.kill().is_ok() {
            drop(self.child.wait());
        }
    }
}

#[test]
#[ignore = "opens a window"]
fn only_the_four_tools_exist() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    let list = window.request("tools/list", json!({}))?;
    let mut names: Vec<_> = list["tools"]
        .as_array()
        .ok_or("tools")?
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["ui_capture", "ui_input", "ui_inspect", "ui_measure"]
    );
    Ok(())
}

#[test]
#[ignore = "opens a window"]
fn unreadable_arguments_have_a_code_and_end_held_input() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    let editor = window.find(json!({"key":"note-editor"}))?["target"].clone();
    let hold = json!([
        {"do":"click","at":{"x":80,"y":30}},
        {"do":"key","code":"KeyZ","press":"down"},
    ]);
    assert_eq!(window.input(&editor, hold)?["held"], json!(["KeyZ"]));
    for tool in ["ui_inspect", "ui_capture", "ui_measure", "ui_input"] {
        let (accepted, body) = window.call(tool, json!({"unknown":1}))?;
        assert!(
            !accepted && body["code"] == "invalid_request",
            "{tool}: {body}"
        );
    }
    let reply = window.input(&editor, json!([{"do":"move"}]))?;
    assert_eq!(reply["held"], json!([]));
    Ok(())
}

#[test]
#[ignore = "opens a window"]
fn a_captured_window_is_a_private_image() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    let before = window.files()?;
    let shot = window.accept("ui_capture", json!({}))?;
    assert_eq!(shot["revision_before"], shot["revision_after"]);
    let path = PathBuf::from(shot["path"].as_str().ok_or("path")?);
    assert!(path.starts_with(window.home.path().join("tmp")));
    assert!(std::fs::read(&path)?.starts_with(b"\x89PNG"));
    for _ in 1..16 {
        window.accept("ui_capture", json!({}))?;
    }
    let (accepted, body) = window.call("ui_capture", json!({}))?;
    assert!(!accepted && body["code"] == "capture_limit", "{body}");
    let after = window.files()?;
    assert_eq!(after.len(), before.len() + 16);
    Ok(())
}

#[test]
#[ignore = "opens a window"]
fn a_measurement_needs_audio_and_valid_steps() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    let before = window.files()?;
    for (request, code) in [
        (json!({"save":true}), "target_unavailable"),
        (json!({"steps":0}), "invalid_request"),
        (json!({"steps":201}), "invalid_request"),
        (json!({"compare":true}), "target_unavailable"),
    ] {
        let (accepted, body) = window.call("ui_measure", request)?;
        assert!(!accepted && body["code"] == code, "{body}");
    }
    assert_eq!(window.files()?, before);
    Ok(())
}

#[test]
#[ignore = "opens a window"]
fn a_disconnected_client_leaves_the_window_open() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    drop((window.input.take(), window.output.take()));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        assert!(window.running()?);
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[test]
#[ignore = "opens a window"]
fn a_broken_frame_ends_the_stream_but_not_the_window() -> Checked {
    let mut window = Window::open("--tracker-lab")?;
    writeln!(window.input.as_mut().ok_or("closed")?, "{{broken")?;
    let mut output = window.output.take().ok_or("closed")?;
    let (sender, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(output.read_line(&mut String::new())));
    assert_eq!(end.recv_timeout(Duration::from_secs(5))??, 0);
    assert!(window.running()?);
    Ok(())
}

const REFUSED: &str = "Files are unavailable in an --mcp-ui lab session";

#[test]
#[ignore = "opens a window"]
fn no_control_reaches_a_file() -> Checked {
    let mut window = Window::open("--connection-lab")?;
    let before = window.files()?;
    for name in [
        "Open…",
        "Save…",
        "Export arrangement as WAV (48 kHz)…",
        "Export copy without source provenance…",
    ] {
        // A changed status shows that this row, not the one before, answered.
        window.click(json!({"key":"title/file"}))?;
        window.row(
            json!({"key":"items","role":"menu","detail":"full"}),
            "Show WAV job status",
        )?;
        assert_ne!(window.status()?, REFUSED);
        window.click(json!({"key":"title/file"}))?;
        window.row(json!({"key":"items","role":"menu","detail":"full"}), name)?;
        assert_eq!(window.status()?, REFUSED, "{name}");
    }
    window.row(json!({"key":"views","detail":"full"}), "Samples")?;
    window.click(json!({"key":"import"}))?;
    let bait = window.home.path().join("work/bait.wav");
    let field = window.find(json!({"key":"wav-path","role":"text_input"}))?;
    let field = &field["target"];
    window.input(field, json!([{"do":"click"},{"do":"text","text":bait}]))?;
    window.click(json!({"key":"import-wav"}))?;
    let shown = window.accept("ui_inspect", json!({"name":REFUSED}))?;
    assert_ne!(shown["matched"], 0, "the import was not refused: {shown}");
    // No command in the palette opens or saves a file.
    let root = window.find(json!({"key":"studio","all":true}))?;
    window.input(
        &root["target"],
        json!([{"do":"key","code":"KeyP","with":{"control":true,"shift":true}}]),
    )?;
    let list = window.find(json!({"role":"list_box","key":"results-1","detail":"full"}))?;
    for row in list["items"].as_array().ok_or("rows")? {
        let name = row["name"].as_str().ok_or("name")?.to_lowercase();
        let file = ["open", "save", "export", "import", "recover", "quit"];
        assert!(!file.iter().any(|word| name.contains(word)), "{name}");
    }
    assert_eq!(window.files()?, before);
    Ok(())
}

/// Pasting works where the desktop has no clipboard, so it is Studio's own.
#[test]
#[ignore = "opens a window"]
fn copied_text_returns_from_the_clipboard_in_memory() -> Checked {
    let mut window = Window::open("--connection-lab")?;
    window.row(json!({"key":"views","detail":"full"}), "Samples")?;
    window.click(json!({"key":"import"}))?;
    let field = window.find(json!({"key":"wav-path","role":"text_input"}))?["target"].clone();
    let with = json!({"control":true});
    window.input(
        &field,
        json!([
            {"do":"click"},
            {"do":"text","text":"lab"},
            {"do":"key","code":"KeyA","with":with},
            {"do":"key","code":"KeyC","with":with},
            {"do":"key","code":"KeyV","with":with},
            {"do":"key","code":"KeyV","with":with},
        ]),
    )?;
    let shown = window.find(json!({"key":"wav-path","role":"text_input"}))?;
    assert_eq!(shown["value"], "lablab");
    Ok(())
}
