//! `inkboard-server serve board.inkboard`: the board as a shared session, on a machine without a screen. See `docs/SERVER.md`.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress, HostTransport, web_link_on};
use inkboard_net::{Identity, IrohTransport, NetConfig, RelaySetting};
use inkboard_server::state::{State, beside, lock, write_private};
use inkboard_server::{Options, Server, open_board, without_direct_addresses};
use inkboard_session::proto::Role;
use inkboard_session::transport::{Connection, Transport};
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Pause between two turns of the loop.
const TURN: Duration = Duration::from_millis(20);
/// How long the relay and the addresses are waited for at start.
const NETWORK_READY: Duration = Duration::from_secs(20);

#[derive(Parser)]
#[command(name = "inkboard-server", version, about = "Serves an Inkboard board as a shared session")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serves one board until stopped (Ctrl+C, SIGTERM or closing the terminal). Whoever holds a link gets in, with its rights.
    Serve(Serve),
}

#[derive(clap::Args)]
#[allow(clippy::struct_excessive_bools, reason = "independent command-line switches")]
struct Serve {
    /// The .inkboard file.
    board: PathBuf,
    /// Makes an empty board when the file does not exist.
    #[arg(long)]
    create: bool,
    /// Name shown in the list of participants.
    #[arg(long, default_value = "Server")]
    name: String,
    /// Guests present at once, at most.
    #[arg(long, default_value_t = 10)]
    max_guests: usize,
    /// Relay to use (https URL). Remembered for the next starts; changing it changes the links.
    #[arg(long)]
    relay: Option<String>,
    /// Leaves this machine's IP addresses out of the links: guests go through the relay (they may still learn the addresses once
    /// connected, when a direct path is set up).
    #[arg(long)]
    hide_addresses: bool,
    /// New link keys: the links given so far stop working.
    #[arg(long)]
    new_links: bool,
    /// Also prints the links (they are always written to `<board>.links`). Anyone who reads them gets in.
    #[arg(long)]
    show_links: bool,
    /// Web page the browser links open.
    #[arg(long, default_value = DEFAULT_WEB_PAGE)]
    web_page: String,
}

/// The listener as the session holds it: dropping it waits for the last messages to leave.
struct Listener(IrohTransport);

impl HostTransport for Listener {
    fn accept(&mut self) -> Option<Box<dyn Connection>> {
        Transport::accept(&mut self.0).map(|c| Box::new(c) as Box<dyn Connection>)
    }
}

fn say(line: &str) {
    eprintln!("{line}");
}

/// Opens the network and returns the listener, the address for the links and the relay they name.
fn open_network(state: &State) -> Result<(Listener, HostAddress, String)> {
    let relays = match &state.relay {
        Some(url) => RelaySetting::custom([url])?,
        None => RelaySetting::Default,
    };
    let cfg = NetConfig { identity: Some(Identity(state.identity)), relays, ready_timeout: NETWORK_READY, ..NetConfig::default() };
    let transport = IrohTransport::host(cfg).context("cannot open the network")?;
    let host = transport.local_id().ok_or_else(|| anyhow!("the network endpoint has no identity"))?;
    let hints = transport.hints()?;
    // browsers only ever go through a relay: links without one would be useless to them
    let Some(relay) = hints.iter().find(|h| h.parse::<SocketAddr>().is_err()).cloned() else {
        match &state.relay {
            Some(url) => bail!("the relay of the links, {url}, cannot be reached. Check the network, or choose another with --relay (the links then change)"),
            None => bail!("no relay can be reached. Check that this machine has access to the Internet, or name a relay with --relay"),
        }
    };
    Ok((Listener(transport), HostAddress { host, relays: hints }, relay))
}

fn links_text(server: &Server, addr: &HostAddress, web_page: &str) -> Result<String> {
    let mut out = String::from("Anyone who holds a link gets in with its rights. `serve --new-links` ends them.\n");
    for (title, role) in [("Edit", Role::Edit), ("Read-only", Role::View)] {
        let native = server.host().link(role, addr)?;
        write!(out, "\n{title}\n  application: {native}\n")?;
        if let Some(web) = web_link_on(web_page, &native) {
            writeln!(out, "  browser:     {web}")?;
        }
    }
    Ok(out)
}

/// Resolves when the system asks the program to end: Ctrl+C, SIGTERM, or the terminal being closed. Registered at once, so that a
/// request made before anybody waits is not missed.
#[cfg(unix)]
fn stop_requested() -> std::io::Result<impl Future<Output = ()> + Send> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
    })
}

/// Resolves when the system asks the program to end: Ctrl+C, Ctrl+Break, the console window being closed, or the machine shutting
/// down. Not a logoff, which Windows also reports when somebody else leaves. Registered at once, as above.
#[cfg(windows)]
fn stop_requested() -> std::io::Result<impl Future<Output = ()> + Send> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown};
    let mut interrupt = ctrl_c()?;
    let mut brk = ctrl_break()?;
    let mut close = ctrl_close()?;
    let mut shutdown = ctrl_shutdown()?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
            _ = shutdown.recv() => {}
        }
    })
}

/// Sets `stop` when the program is asked to end. On its own thread, which is the only place that needs an async runtime.
fn watch_for_stop(stop: Arc<AtomicBool>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let requested = {
        let _guard = runtime.enter();
        stop_requested()?
    };
    std::thread::Builder::new().name("inkboard-signals".to_owned()).spawn(move || {
        runtime.block_on(requested);
        stop.store(true, Ordering::SeqCst);
    })?;
    Ok(())
}

fn serve(args: &Serve) -> Result<()> {
    let _lock = lock(&args.board)?;
    let board = open_board(&args.board, args.create)?;

    let state_path = beside(&args.board, ".serve");
    let mut state = State::load_or_fresh(&state_path)?;
    if args.new_links {
        // a revocation holds even if this start fails afterwards
        state.new_links()?;
        state.save(&state_path)?;
    }
    if let Some(url) = &args.relay {
        RelaySetting::custom([url])?;
        state.relay = Some(url.clone());
    }

    let stop = Arc::new(AtomicBool::new(false));
    watch_for_stop(stop.clone())?;

    let (listener, addr, relay) = open_network(&state)?;
    // kept only now that the network is up: a start that fails uses no numbers and remembers no unreachable relay
    state.relay.get_or_insert_with(|| relay.clone());
    let first_participant = state.next_start()?;
    state.save(&state_path)?;
    let addr = if args.hide_addresses { without_direct_addresses(&addr) } else { addr };

    let options = Options { name: args.name.clone(), max_guests: args.max_guests, keys: state.keys.clone(), first_participant, entropy_seed: None };
    let mut server = Server::start(args.board.clone(), board, options, Box::new(listener))?;

    let links = links_text(&server, &addr, &args.web_page)?;
    let links_path = beside(&args.board, ".links");
    write_private(&links_path, links.as_bytes()).with_context(|| format!("cannot write {}", links_path.display()))?;
    say(&format!("serving {} through {relay}", args.board.display()));
    say(&format!("links written to {}", links_path.display()));
    if args.show_links {
        println!("{links}");
    }

    let clock = Instant::now();
    let now = || u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX);
    while !stop.load(Ordering::SeqCst) {
        for line in server.step(now()) {
            say(&line);
        }
        std::thread::sleep(TURN);
    }

    say("stopping");
    for line in server.shutdown(now()).map_err(|why| anyhow!("the board could not be saved: {why}"))? {
        say(&line);
    }
    say("stopped");
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve(&args),
    }
}
