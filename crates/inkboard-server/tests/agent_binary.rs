//! The real `inkboard-mcp` program drawing on a served board. Apart from the other tests because it starts processes (see
//! `program.rs`). The server runs on the simulated network; the program only talks to it over the loopback interface.

use inkboard_core::model::Document;
use inkboard_core::serial;
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress};
use inkboard_server::agent::{AgentLink, folder_discovery};
use inkboard_server::folder::{DEFAULT_MAX_BOARDS, Folder, FolderOptions, FolderServer, WallClock};
use inkboard_server::state::{BoardState, beside};
use inkboard_session::crypto::{FrameCipher, SecureChannel, SeededEntropy, Side, join_proof};
use inkboard_session::proto::Role;
use inkboard_session::sim::{NetConfig, SimNet};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, JsonCodec};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `inkboard-mcp`, built beside the server's program. `cargo test --workspace` has built it; `-p inkboard-server` alone has not.
fn mcp_program() -> PathBuf {
    let server = PathBuf::from(env!("CARGO_BIN_EXE_inkboard-server"));
    let program = server.with_file_name(format!("inkboard-mcp{}", std::env::consts::EXE_SUFFIX));
    if !program.exists() {
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "-p", "inkboard-mcp", "--bin", "inkboard-mcp"]).current_dir(env!("CARGO_MANIFEST_DIR"));
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success(), "cannot build inkboard-mcp");
    }
    program
}

#[test]
fn what_the_program_draws_reaches_the_guests_who_cannot_undo_it() {
    let dir = Dir(std::env::temp_dir().join(format!("inkboard-agent-binary-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let boards = dir.0.join("boards");
    std::fs::create_dir_all(&boards).unwrap();
    let board = boards.join("plan.inkboard");
    serial::save(&Document::new("plan"), &board).unwrap();
    let program = mcp_program();

    let net = SimNet::new(3, NetConfig::ideal());
    let options = FolderOptions {
        name: "Server".to_owned(),
        max_guests: 3,
        max_boards: DEFAULT_MAX_BOARDS,
        address: HostAddress { host: "host".to_owned(), relays: Vec::new() },
        web_page: DEFAULT_WEB_PAGE.to_owned(),
        wall: WallClock::system(),
        entropy_seed: Some(11),
    };
    let (mut server, _) = FolderServer::start(Folder::open(&boards).unwrap(), options, Box::new(net.transport("host")), net.now()).unwrap();
    server.attach_agent(AgentLink::start(folder_discovery(&boards)).unwrap());

    let ticket = BoardState::load(&beside(&board, ".serve"), "plan").unwrap().unwrap().keys.ticket(Role::Edit, "host", &[]).unwrap();
    let cfg = ClientConfig::new("Anna", ticket.role, join_proof(&ticket.key, "Anna", ticket.role));
    let mut chan = SecureChannel::new(FrameCipher::new(&ticket.key, Side::Guest), Box::new(JsonCodec), Box::new(SeededEntropy::new(5)), 1 << 22);
    let mut conn = net.transport("Anna").connect("host").unwrap();
    let mut anna = Client::new(cfg);
    anna.connect(net.now());
    let mut pass = |server: &mut FolderServer, anna: &mut Client, ms: u64| {
        for _ in 0..ms.div_ceil(10) {
            net.advance(10);
            server.step(net.now());
            while let Some(frame) = conn.recv() {
                if let Ok(msg) = chan.open(&frame) {
                    let _ = anna.handle(msg, net.now());
                }
            }
            anna.tick(net.now());
            for m in anna.take_outbox() {
                if let Ok(f) = chan.seal(&m) {
                    let _ = conn.send(&f);
                }
            }
        }
    };
    pass(&mut server, &mut anna, 200);
    assert_eq!(anna.doc().pages[0].objects.len(), 0);

    let home = dir.0.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(program)
        .args([std::ffi::OsStr::new("--root"), boards.as_os_str(), "--live-file".as_ref(), folder_discovery(&boards).as_os_str()])
        .envs([("APPDATA", &home), ("XDG_DATA_HOME", &home), ("HOME", &home)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, answers) = channel::<Value>();
    std::thread::spawn(move || {
        for line in stdout.lines().map_while(Result::ok) {
            if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                break;
            }
        }
    });
    // a path as an agent gives it: relative to the root
    let call =
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "add_shape", "arguments": {"path": "plan.inkboard", "geom": "rect"}}});
    writeln!(stdin, "{call}").unwrap();
    let mut answer = None;
    for _ in 0..30_000 {
        pass(&mut server, &mut anna, 10);
        if let Ok(v) = answers.recv_timeout(Duration::from_millis(1)) {
            answer = Some(v);
            break;
        }
    }
    drop(stdin);
    child.wait().unwrap();
    let answer = answer.expect("no answer");
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let result: Value = serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(result["untrusted_text"].is_string(), "{result}");
    let id = result["id"].as_str().unwrap().into();

    pass(&mut server, &mut anna, 200);
    assert!(anna.doc().pages[0].get(&id).is_some(), "the guest sees it");
    anna.request_undo(false);
    pass(&mut server, &mut anna, 200);
    assert!(anna.doc().pages[0].get(&id).is_some(), "and cannot undo it");
}
