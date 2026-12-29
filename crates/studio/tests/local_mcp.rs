//! Exercise the actual binary, inherited Linux pipes and pinned SDK.
#![cfg(target_os = "linux")]
use rustix::pipe::fcntl_setpipe_size;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

struct Client {
    child: Child,
    out: BufReader<ChildStdout>,
}

impl Client {
    fn new(flags: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pertylizer-studio"))
            .args([
                "--mcp-read",
                "--project",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../fixtures/native-projects/subtractive-voice.ptz.zip"
                ),
            ])
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        fcntl_setpipe_size(&out, 4096).unwrap();
        Self {
            child,
            out: BufReader::new(out),
        }
    }
    fn send(&mut self, data: &[u8]) {
        self.child.stdin.as_mut().unwrap().write_all(data).unwrap();
    }
    fn reply(&mut self) -> Value {
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n') && line.len() <= 16384);
        serde_json::from_str(&line).unwrap()
    }
    fn ask(&mut self, id: u32, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.send(format!("{request}\n").as_bytes());
        let reply = self.reply();
        assert_eq!(reply["id"], id);
        reply
    }
    fn initialize(&mut self) {
        let request = json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"local","version":"1"}}});
        let line = format!("{request}\n");
        self.send(&line.as_bytes()[..12]);
        self.send(&line.as_bytes()[12..]);
        assert_eq!(self.reply()["result"]["protocolVersion"], "2025-11-25");
        self.send(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n");
    }
    fn pipeline(&mut self) {
        let mut messages = Vec::new();
        for id in 1..=33 {
            writeln!(
                messages,
                "{}",
                json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":{}})
            )
            .unwrap();
            if id == 10 {
                writeln!(messages,"{}",json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}})).unwrap();
            }
        }
        self.send(&messages);
    }
    fn diagnostics(&mut self) -> String {
        let mut text = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }
    fn exit(&mut self, limit: Duration) -> bool {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.success();
            }
            assert!(start.elapsed() < limit, "MCP host did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
            self.child.wait().unwrap();
        }
    }
}

const READ: &[&str] = &["--allow-project", "--allow-analysis"];

#[test]
fn discovery_and_calls_obey_launch_grants() {
    for flags in [&[][..], &READ[..1], READ] {
        let mut client = Client::new(flags);
        client.initialize();
        let catalog = client.ask(1, "tools/list", json!({}));
        let list = catalog["result"]["tools"].as_array().unwrap();
        assert_eq!(list.len(), flags.len());
        assert!(
            list.iter()
                .all(|tool| tool["annotations"]["readOnlyHint"] == true)
        );
        let guessed = client.ask(
            2,
            "tools/call",
            json!({"name":"v2_write_parameter","arguments":{}}),
        );
        assert_eq!(guessed["error"]["code"], -32602);
        let project = client.ask(3, "tools/call", json!({"name":"v2_project","arguments":{}}));
        assert_eq!(project["error"].is_object(), flags.is_empty());
        let data = &project["result"]["structuredContent"];
        let selection = json!({"revision":data["revision"],"pattern":"11"});
        let report = client.ask(
            4,
            "tools/call",
            json!({"name":"v2_analyze_pattern","arguments":selection}),
        );
        if flags == READ {
            assert_eq!(data["patterns"], json!(["11"]));
            let result = &report["result"]["structuredContent"];
            assert_eq!(result["revision"], data["revision"]);
            assert_eq!(result["note_count"], 4);
            assert_eq!(result["chords"], json!([{"root":9,"quality":"minor"}]));
            for bad in [
                json!({"after":null}),
                json!({"unexpected":1}),
                json!({"after":{"revision":"foreign","pattern":"11"}}),
            ] {
                let rejected = client.ask(
                    5,
                    "tools/call",
                    json!({"name":"v2_project","arguments":bad}),
                );
                assert_eq!(rejected["result"]["isError"], true, "{rejected}");
            }
        } else {
            assert!(report["error"].is_object());
        }
        drop(client.child.stdin.take());
        assert!(client.exit(Duration::from_secs(3)));
    }
}

/// ADR-0108: a session never speaks the newer version, and gives no cache hints.
#[test]
fn initialize_with_a_newer_version_is_answered_with_the_session_version() {
    let mut client = Client::new(READ);
    let info = client.ask(
        0,
        "initialize",
        json!({"protocolVersion":"2026-07-28","capabilities":{},"clientInfo":{"name":"new","version":"1"}}),
    );
    assert_eq!(info["result"]["protocolVersion"], "2025-11-25");
    client.send(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n");
    let tools = client.ask(1, "tools/list", json!({}));
    assert!(tools["result"]["tools"].is_array());
    assert!(tools["result"].get("cacheScope").is_none());
}

#[test]
fn inline_catalog_is_private_and_session_cannot_be_replaced() {
    let mut client = Client::new(READ);
    let params = json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"test","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}});
    let info = client.ask(1, "server/discover", params.clone());
    assert!(info["result"]["capabilities"]["tools"].is_object());
    let tools = client.ask(2, "tools/list", params.clone());
    assert_eq!(tools["result"]["cacheScope"], "private");
    let second=client.ask(3,"initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"other","version":"1"}}));
    assert!(second["error"].is_object());
    assert_eq!(
        client.ask(4, "tools/list", params)["result"]["tools"],
        tools["result"]["tools"]
    );
}

#[test]
fn stalled_pipeline_resumes_in_order_or_terminates_on_hangup() {
    for hangup in [false, true] {
        let mut client = Client::new(READ);
        client.initialize();
        client.pipeline();
        assert!(!client.out.fill_buf().unwrap().is_empty());
        if hangup {
            drop(client.child.stdin.take());
            let clean = client.exit(Duration::from_secs(3));
            let diagnostics = client.diagnostics();
            if !clean {
                assert!(diagnostics.contains("undelivered 1"), "{diagnostics}");
            }
        } else {
            for id in 1..=33 {
                let reply = client.reply();
                assert_eq!(reply["id"], id);
                assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 2);
            }
        }
    }
}

#[test]
fn stalled_output_expires_even_with_a_slow_reader() {
    let mut client = Client::new(READ);
    client.initialize();
    let start = Instant::now();
    client.pipeline();
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(900));
        client.out.get_mut().read_exact(&mut [0; 16]).unwrap();
    }
    assert!(!client.exit(Duration::from_secs(5)));
    assert!(
        client
            .diagnostics()
            .contains("undelivered 1, abandoned staging 0")
    );
    assert!(start.elapsed() >= Duration::from_secs(5));
}

#[test]
fn unterminated_oversized_input_closes_without_a_reply() {
    let mut client = Client::new(READ);
    client.initialize();
    client.send(&vec![b' '; 65536]);
    assert!(!client.exit(Duration::from_secs(3)));
    assert!(client.out.fill_buf().unwrap().is_empty());
}

#[test]
fn abandoned_partial_request_is_reported_separately() {
    let mut client = Client::new(READ);
    client.initialize();
    client.send(b"{");
    // Make sure this byte has entered the reader before closing the pipe.
    let start = Instant::now();
    while rustix::io::ioctl_fionread(client.child.stdin.as_ref().unwrap()).unwrap() != 0 {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(client.child.stdin.take());
    assert!(client.exit(Duration::from_secs(3)));
    let diagnostics = client.diagnostics();
    assert!(
        diagnostics.contains("undelivered 0, abandoned staging 1"),
        "{diagnostics}"
    );
}

#[test]
fn stale_and_malformed_selections_cannot_read_notes() {
    let revision = {
        let mut first = Client::new(READ);
        first.initialize();
        first.ask(1,"tools/call",json!({"name":"v2_project","arguments":{}}))["result"]["structuredContent"]["revision"].clone()
    };
    let mut client = Client::new(READ);
    client.initialize();
    let overview = client.ask(1, "tools/call", json!({"name":"v2_project","arguments":{}}));
    let current = &overview["result"]["structuredContent"]["revision"];
    assert_ne!(current, &revision);
    for args in [
        json!({"revision":revision,"pattern":"11"}),
        json!({"revision":current,"pattern":"011"}),
        json!({"revision":current,"pattern":"0"}),
    ] {
        let refused = client.ask(
            2,
            "tools/call",
            json!({"name":"v2_analyze_pattern","arguments":args}),
        );
        assert_eq!(
            refused["result"]["structuredContent"],
            json!({"code":"invalid_selection"}),
            "{refused}"
        );
    }
    for args in [
        json!({"revision":current}),
        json!({"pattern":"11"}),
        json!({"revision":current,"pattern":"11","extra":0}),
    ] {
        let refused = client.ask(
            3,
            "tools/call",
            json!({"name":"v2_analyze_pattern","arguments":args}),
        );
        assert_eq!(refused["result"]["isError"], true, "{refused}");
    }
}
#[test]
fn refused_inline_call_still_establishes_a_session() {
    let mut client = Client::new(READ);
    let params = json!({"name":"unknown","arguments":{},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"test","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}});
    assert!(client.ask(1, "tools/call", params)["error"].is_object());
    let second = client.ask(2,"initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"other","version":"1"}}));
    assert_eq!(second["error"]["code"], -32600);
}

#[test]
fn incomplete_handshake_does_not_consume_the_session() {
    let mut client = Client::new(READ);
    let rejected = client.ask(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{}}),
    );
    assert_eq!(rejected["error"]["code"], -32602);
    client.initialize();
    assert!(client.ask(2, "tools/list", json!({}))["result"]["tools"].is_array());
}
