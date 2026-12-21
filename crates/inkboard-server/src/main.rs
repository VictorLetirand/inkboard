//! `inkboard-server serve board.inkboard`: the board as a shared session, on a machine without a screen; `serve <folder>` does it for
//! every board of a folder. See `docs/SERVER.md`.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress, HostTransport};
use inkboard_net::{Identity, IrohTransport, NetConfig, RelaySetting};
use inkboard_server::agent::{AgentLink, board_discovery, folder_discovery};
use inkboard_server::auth::{McpToken, PASSWORD_ENV, Password, Rules, listen_allowed, random_token};
use inkboard_server::folder::{DEFAULT_MAX_BOARDS, Folder, FolderOptions, FolderServer, Revoke, WallClock};
use inkboard_server::http::{self, Mcp, Settings, SystemClock, Timing};
use inkboard_server::points;
use inkboard_server::state::{State, beside, lock, write_private};
use inkboard_server::web::WebDir;
use inkboard_server::{Options, Server, links_text, open_board, without_direct_addresses};
use inkboard_session::crypto::OsEntropy;
use inkboard_session::transport::{Connection, Transport};
use inkboard_storage::{Lease, LocalFolder, Mirror, Report, S3, S3Settings, Storage};
use std::net::{SocketAddr, TcpListener};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The folder is copied to its mirror this often.
const MIRROR_EVERY: Duration = Duration::from_secs(10);
/// A renewal of the right to work on the copy that failed is tried again after this long.
const RENEW_AGAIN: Duration = Duration::from_secs(1);
/// Pause between two turns of the loop.
const TURN: Duration = Duration::from_millis(20);
/// How long the relay and the addresses are waited for at start.
const NETWORK_READY: Duration = Duration::from_secs(20);
/// A turn of the loop longer than this is said: nobody was served meanwhile.
const SLOW_TURN: Duration = Duration::from_secs(2);

#[derive(Parser)]
#[command(name = "inkboard-server", version, about = "Serves Inkboard boards as shared sessions")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant, reason = "one value, read once from the command line")]
enum Command {
    /// Serves one board, or every board of a folder, until stopped (Ctrl+C, SIGTERM or closing the terminal). Whoever holds a link
    /// gets in, with its rights.
    Serve(Serve),
    /// Lists the restore points of a board served with --agent, or puts one back (stop the server first).
    Restore(RestoreArgs),
    /// Writes a new token for `--mcp-token-file` on the standard output: 32 random bytes of the system, as text.
    McpToken,
}

#[derive(clap::Args)]
struct RestoreArgs {
    /// The .inkboard file, as served (also for a board of a served folder).
    #[arg(value_name = "BOARD")]
    board: PathBuf,
    /// The point to put back, by its name in the list; without it the points are listed.
    #[arg(value_name = "POINT")]
    point: Option<String>,
}

fn restore(args: &RestoreArgs) -> Result<()> {
    let said = match &args.point {
        Some(name) => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            points::restore(&args.board, name, now)?
        }
        None => points::list(&args.board)?,
    };
    for line in said {
        println!("{line}");
    }
    Ok(())
}

#[derive(clap::Args)]
#[allow(clippy::struct_excessive_bools, reason = "independent command-line switches")]
struct Serve {
    /// The .inkboard file, or a folder: every .inkboard file in it is then served.
    #[arg(value_name = "BOARD_OR_FOLDER", required_unless_present = "new_links")]
    board: Option<PathBuf>,
    /// Makes an empty board when the file does not exist (one board only).
    #[arg(long)]
    create: bool,
    /// Keeps a copy of the served folder in another folder, or in a bucket (`s3://bucket/prefix`, with --s3-endpoint and the keys in
    /// `INKBOARD_S3_ACCESS_KEY_ID` and `INKBOARD_S3_SECRET_ACCESS_KEY`): the served folder is filled from it at the start when it lacks its
    /// files, and what the server writes is copied to it every few seconds and when it stops. One server per copy. The copy holds the
    /// keys of the links: protect it as the folder.
    #[arg(long, value_name = "FOLDER_OR_S3_URL")]
    mirror: Option<String>,
    /// How long the right to work on the copy of --mirror lasts without being renewed, in seconds. A second server started on the same
    /// copy waits (and takes over when this server stops, or when it has not renewed for this long); this server stops serving if it
    /// cannot renew for two thirds of it.
    #[arg(long, value_name = "SECONDS", default_value_t = 30, value_parser = clap::value_parser!(u64).range(6..=3600))]
    mirror_lease_seconds: u64,
    /// Address of the S3-compatible service of --mirror s3://... (for Cloudflare R2: https://<account>.r2.cloudflarestorage.com).
    /// Also read from `INKBOARD_S3_ENDPOINT`.
    #[arg(long, value_name = "URL")]
    s3_endpoint: Option<String>,
    /// Region of the bucket; `auto` suits R2.
    #[arg(long, value_name = "REGION", default_value = "auto")]
    s3_region: String,
    /// Name shown in the list of participants.
    #[arg(long, default_value = "Server")]
    name: String,
    /// Guests present at once on a board, at most.
    #[arg(long, default_value_t = 10)]
    max_guests: usize,
    /// Boards of a folder served at once, at most [default: 50].
    #[arg(long, value_name = "N")]
    max_boards: Option<NonZeroUsize>,
    /// Relay to use (https URL). Remembered for the next starts; changing it changes the links.
    #[arg(long)]
    relay: Option<String>,
    /// Leaves this machine's IP addresses out of the links: guests go through the relay (they may still learn the addresses once
    /// connected, when a direct path is set up).
    #[arg(long)]
    hide_addresses: bool,
    /// New link keys: the links given so far stop working. For a folder, name the boards (`--new-links <ID>`, which may be repeated)
    /// or add `--all`.
    #[arg(long, value_name = "ID", num_args = 0..=1, default_missing_value = "", action = clap::ArgAction::Append)]
    new_links: Option<Vec<String>>,
    /// With --new-links, for a folder: every board.
    #[arg(long, requires = "new_links")]
    all: bool,
    /// Also prints the links (they are always written to `<board>.links`). Anyone who reads them gets in.
    #[arg(long)]
    show_links: bool,
    /// Web page the browser links open.
    #[arg(long, default_value = DEFAULT_WEB_PAGE)]
    web_page: String,
    /// Lets an agent on this machine draw on the boards, through `inkboard-mcp --live-file <the file said at start>`. Opens a
    /// port on 127.0.0.1, which every account of the machine can reach: the token in that file is what protects it.
    #[arg(long)]
    agent: bool,
    /// For a folder: a home page, behind a password, to list, create and import boards and renew their links [default address:
    /// 127.0.0.1:8090].
    #[arg(long, value_name = "ADDR:PORT", num_args = 0..=1, default_missing_value = "127.0.0.1:8090")]
    http: Option<SocketAddr>,
    /// File holding the password of the home page, 12 characters at least. Without it, the `INKBOARD_PASSWORD` variable is read.
    #[arg(long, value_name = "FILE", requires = "http")]
    password_file: Option<PathBuf>,
    /// The https address browsers reach the home page at, through a proxy.
    #[arg(long, value_name = "URL", requires = "http")]
    public_url: Option<String>,
    /// Lets the home page listen beyond this machine without https: the password, the session and the links can then be read on
    /// the network.
    #[arg(long, requires = "http")]
    plain_http: bool,
    /// Another name the home page answers to (a host name or address, with or without a port). May be repeated.
    #[arg(long, value_name = "HOST", requires = "http")]
    allow_host: Vec<String>,
    /// The built web client (`dist/` of `scripts/build_web`), served at /app/ to everybody. It must be of this version.
    #[arg(long, value_name = "DIR", requires = "http")]
    web_dir: Option<PathBuf>,
    /// Largest file the home page may import, in MB.
    #[arg(long, value_name = "MB", requires = "http", default_value_t = 32, value_parser = clap::value_parser!(u16).range(1..=256))]
    max_import_mb: u16,
    /// Lets an AI client on another machine draw on the boards of the folder through `/mcp` of the home page (MCP over HTTP). **The
    /// token gives write access to every board of the folder**, and what guests write may try to steer the agent. Needs --http and
    /// --mcp-token-file.
    #[arg(long, requires = "http")]
    mcp_http: bool,
    /// File holding the token of the remote agent, 32 characters at least and not the password of the home page (`inkboard-server
    /// mcp-token` makes one). Read once: to change it, restart.
    #[arg(long, value_name = "FILE", requires = "mcp_http")]
    mcp_token_file: Option<PathBuf>,
    /// The remote agent may only look and render.
    #[arg(long, requires = "mcp_http")]
    mcp_read_only: bool,
}

impl Serve {
    /// The path to serve, and what follows each `--new-links` (empty when it is given alone).
    fn target(&self) -> Result<(PathBuf, Vec<String>)> {
        let mut values = self.new_links.clone().unwrap_or_default();
        if let Some(path) = &self.board {
            return Ok((path.clone(), values));
        }
        // `serve --new-links plan.inkboard`: what follows the option is the board
        match values.last_mut() {
            Some(last) if !last.is_empty() => Ok((PathBuf::from(std::mem::take(last)), values)),
            _ => bail!("name the board or the folder to serve"),
        }
    }
}

/// Everything about the home page that can be refused, checked before anything is written: the port is taken here.
fn prepare_page(args: &Serve, folder: &Path) -> Result<Option<(TcpListener, Settings)>> {
    let Some(address) = args.http else { return Ok(None) };
    listen_allowed(address, args.public_url.is_some(), args.plain_http)?;
    let password = Password::read(args.password_file.as_deref(), std::env::var_os(PASSWORD_ENV))?;
    let mcp = if args.mcp_http {
        let file = args.mcp_token_file.as_deref().ok_or_else(|| anyhow!("--mcp-http needs --mcp-token-file (`inkboard-server mcp-token` makes a token)"))?;
        Some(Mcp { token: McpToken::read(file, &password)?, read_only: args.mcp_read_only })
    } else {
        None
    };
    let web = args.web_dir.as_deref().map(|dir| WebDir::open(dir, env!("CARGO_PKG_VERSION"))).transpose()?;
    // the client is served without the password: no secret may be in its folder
    for secret in [Some(folder), args.password_file.as_deref(), args.mcp_token_file.as_deref()].into_iter().flatten() {
        if web.as_ref().is_some_and(|web| web.holds(secret)) {
            bail!("{} is inside --web-dir, from which everybody could download it", secret.display());
        }
    }
    let listener = TcpListener::bind(address).with_context(|| format!("cannot listen on {address}"))?;
    let settings = Settings {
        password,
        rules: Rules::new(listener.local_addr()?, args.public_url.as_deref(), &args.allow_host)?,
        web,
        max_import: usize::from(args.max_import_mb) << 20,
        plain_warning: args.plain_http && args.public_url.is_none(),
        timing: Timing::default(),
        clock: Arc::new(SystemClock::default()),
        log: Arc::new(say),
        mcp,
        read_import: None,
    };
    Ok(Some((listener, settings)))
}

/// Opens the home page, and says where it is.
fn open_page(listener: TcpListener, settings: Settings) -> Result<(http::Page, http::Calls)> {
    let address = listener.local_addr()?;
    match settings.rules.public_origin() {
        Some(public) => say(&format!("home page: {public}/ (listening on {address})")),
        None => say(&format!("home page: http://{address}/")),
    }
    if settings.mcp.is_some() {
        let how = if settings.mcp.as_ref().is_some_and(|m| m.read_only) { "read-only" } else { "it can write on every board of the folder" };
        say(&format!("remote agent: /mcp is open to whoever holds the token ({how})"));
    }
    if settings.plain_warning {
        say(&format!("WARNING: no https. {}", http::plain_http_warning(settings.mcp.is_some())));
    }
    http::start(listener, settings)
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

/// The agent's local server, published in `discovery`. Without it the boards are served all the same, and it is said.
fn open_agent(discovery: &Path) -> Option<AgentLink> {
    match AgentLink::start(discovery.to_owned()) {
        Ok(link) => {
            say(&format!("agent: waiting for inkboard-mcp --live-file {}", discovery.display()));
            Some(link)
        }
        Err(e) => {
            say(&format!("ERROR: agent not available, serving without it: {e:#}"));
            None
        }
    }
}

/// One turn of the loop, with its lines said, and said too when it held everybody up.
fn turn(step: impl FnOnce() -> Vec<String>) {
    let started = Instant::now();
    for line in step() {
        say(&line);
    }
    let took = started.elapsed();
    if took >= SLOW_TURN {
        say(&format!("the server was busy for {} s: nothing was served meanwhile", took.as_secs()));
    }
}

/// Opens the network and returns the listener, the address for the links and the relay they name.
fn open_network(identity: [u8; 32], relay: Option<&str>) -> Result<(Listener, HostAddress, String)> {
    let relays = match relay {
        Some(url) => RelaySetting::custom([url])?,
        None => RelaySetting::Default,
    };
    let cfg = NetConfig { identity: Some(Identity(identity)), relays, ready_timeout: NETWORK_READY, ..NetConfig::default() };
    let transport = IrohTransport::host(cfg).context("cannot open the network")?;
    let host = transport.local_id().ok_or_else(|| anyhow!("the network endpoint has no identity"))?;
    let hints = transport.hints()?;
    // browsers only ever go through a relay: links without one would be useless to them
    let Some(found) = hints.iter().find(|h| h.parse::<SocketAddr>().is_err()).cloned() else {
        match relay {
            Some(url) => bail!("the relay of the links, {url}, cannot be reached. Check the network, or choose another with --relay (the links then change)"),
            None => bail!("no relay can be reached. Check that this machine has access to the Internet, or name a relay with --relay"),
        }
    };
    Ok((Listener(transport), HostAddress { host, relays: hints }, found))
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
    let (path, new_links) = args.target()?;
    if path.is_dir() { serve_folder(args, &path, &new_links) } else { serve_board(args, &path, &new_links) }
}

fn serve_board(args: &Serve, path: &Path, new_links: &[String]) -> Result<()> {
    if args.http.is_some() {
        bail!("--http is for a folder; {} is not one", path.display());
    }
    if args.all || args.max_boards.is_some() {
        bail!("--all and --max-boards are for a folder; {} is not one", path.display());
    }
    if let Some(value) = new_links.iter().find(|v| !v.is_empty()) {
        bail!("--new-links takes no value for one board (got {value:?}): names are for the boards of a folder");
    }
    let _lock = lock(path)?;
    let board = open_board(path, args.create)?;

    let state_path = beside(path, ".serve");
    let mut state = State::load_or_fresh(&state_path)?;
    if !new_links.is_empty() {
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

    let (listener, addr, relay) = open_network(state.identity, state.relay.as_deref())?;
    // kept only now that the network is up: a start that fails uses no numbers and remembers no unreachable relay
    state.relay.get_or_insert_with(|| relay.clone());
    let first_participant = state.next_start()?;
    state.save(&state_path)?;
    let addr = if args.hide_addresses { without_direct_addresses(&addr) } else { addr };

    let options = Options { name: args.name.clone(), max_guests: args.max_guests, keys: state.keys.clone(), first_participant, entropy_seed: None };
    let mut server = Server::start(path.to_owned(), board, options, Box::new(listener))?;

    let links = links_text(&state.keys, &addr, &args.web_page, "`serve --new-links` ends them.")?;
    let links_path = beside(path, ".links");
    write_private(&links_path, links.as_bytes()).with_context(|| format!("cannot write {}", links_path.display()))?;
    say(&format!("serving {} through {relay}", path.display()));
    say(&format!("links written to {}", links_path.display()));
    if args.show_links {
        println!("{links}");
    }

    if args.agent
        && let Some(link) = open_agent(&board_discovery(path))
    {
        server.attach_agent(link);
    }

    let clock = Instant::now();
    let now = || u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX);
    while !stop.load(Ordering::SeqCst) {
        turn(|| server.step(now()));
        std::thread::sleep(TURN);
    }

    say("stopping");
    for line in server.shutdown(now()).map_err(|why| anyhow!("the board could not be saved: {why}"))? {
        say(&line);
    }
    say("stopped");
    Ok(())
}

/// Whose links `--new-links` and `--all` ask to renew.
fn revocation(all: bool, new_links: &[String]) -> Result<Option<Revoke>> {
    if new_links.is_empty() {
        return Ok(None);
    }
    let named: Vec<String> = new_links.iter().filter(|v| !v.is_empty()).cloned().collect();
    match (all, named.is_empty(), named.len() == new_links.len()) {
        (true, true, _) => Ok(Some(Revoke::All)),
        (true, false, _) => bail!("--new-links takes either names or --all, not both"),
        (false, _, true) => Ok(Some(Revoke::Boards(named))),
        (false, _, false) => bail!("for a folder, say whose links: --new-links <ID>, or --new-links --all"),
    }
}

/// Prints the links of the boards that just got some.
fn show(server: &mut FolderServer, wanted: bool) {
    for (id, path) in server.take_new_links() {
        if !wanted {
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(links) => println!("== {id}\n{links}"),
            Err(e) => say(&format!("[{id}] cannot read {}: {e}", path.display())),
        }
    }
}

fn say_report(what: &str, report: &Report) {
    for (verb, names) in [("copied here", &report.downloaded), ("copied to the mirror", &report.uploaded), ("removed from the mirror", &report.deleted)] {
        if !names.is_empty() {
            say(&format!("mirror: {what}: {} {verb}", names.len()));
        }
    }
    for name in &report.conflicts {
        say(&format!("mirror: {name} differs from its copy and was changed on both sides: left as it is on both"));
    }
    for (name, why) in &report.failed {
        say(&format!("mirror: {name}: {why} (will be tried again)"));
    }
    for note in &report.notes {
        say(&format!("mirror: {note}"));
    }
}

/// Where the right to work on a copy is kept, in the copy itself.
const LEASE_NAME: &str = "leases/server";

fn wall_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Waits until this server holds the right to work on the copy (another server may hold it), or `stop` is set (`None`).
fn take_the_copy(remote: &Arc<dyn Storage>, ttl: u64, stop: &AtomicBool) -> Result<Option<Lease>> {
    let owner = format!("{}-{:x}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let mut said = false;
    while !stop.load(Ordering::SeqCst) {
        match Lease::acquire(remote.clone(), LEASE_NAME, &owner, ttl, wall_seconds()).map_err(|e| anyhow!("the mirror cannot be used: {e}"))? {
            Ok(lease) => {
                if said {
                    say("mirror: the copy is free: this server takes it");
                }
                return Ok(Some(lease));
            }
            Err(held) => {
                if !said {
                    said = true;
                    say(&format!(
                        "mirror: another server works on this copy (until {} s from now unless it renews): waiting for it to stop",
                        held.until.saturating_sub(wall_seconds())
                    ));
                }
                for _ in 0..20 {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(TURN * 5);
                }
            }
        }
    }
    Ok(None)
}

/// What the threads of the mirror know of the right to work on the copy.
struct RightState {
    /// Time of day, in seconds, until when it is sure: its end, less the margin.
    until: AtomicU64,
    /// Once lost it stays lost, even if a late renewal succeeds.
    lost: AtomicBool,
    /// Nothing more to keep: the threads end.
    done: AtomicBool,
}

impl RightState {
    fn sure(&self) -> bool {
        !self.lost.load(Ordering::SeqCst) && wall_seconds() < self.until.load(Ordering::SeqCst)
    }

    /// Waits for a thread that works on the copy, no longer than the right is sure. Whether the thread ended.
    fn wait<T>(&self, thread: &JoinHandle<T>) -> bool {
        while !thread.is_finished() {
            if !self.sure() {
                return false;
            }
            std::thread::sleep(TURN);
        }
        true
    }
}

/// The right to work on the copy, kept by two threads: one renews it, the other waits for no storage and tells the server to stop
/// before it ends, so that a call that hangs cannot keep the server working while another takes over.
struct Right {
    state: Arc<RightState>,
    renewing: JoinHandle<Lease>,
}

impl Right {
    /// If the right is lost (another server took it) or cannot be renewed for two thirds of `ttl`, `stop` is set.
    fn keep(mut lease: Lease, ttl: u64, renew_every: Duration, stop: Arc<AtomicBool>) -> Self {
        let margin = ttl / 3;
        let state =
            Arc::new(RightState { until: AtomicU64::new(lease.expires().saturating_sub(margin)), lost: AtomicBool::new(false), done: AtomicBool::new(false) });
        std::thread::spawn({
            let (state, stop) = (state.clone(), stop.clone());
            move || {
                while !state.done.load(Ordering::SeqCst) && !state.lost.load(Ordering::SeqCst) {
                    if !state.sure() && !state.lost.swap(true, Ordering::SeqCst) {
                        say("mirror: the right ends too soon to be sure of it: stopping, nothing more is copied");
                        stop.store(true, Ordering::SeqCst);
                    }
                    std::thread::sleep(TURN * 5);
                }
            }
        });
        let renewing = std::thread::spawn({
            let state = state.clone();
            move || {
                let (mut next, mut failing) = (Instant::now() + renew_every, false);
                while !state.done.load(Ordering::SeqCst) && !state.lost.load(Ordering::SeqCst) {
                    std::thread::sleep(TURN * 5);
                    if Instant::now() < next {
                        continue;
                    }
                    next = Instant::now() + renew_every;
                    match lease.renew(wall_seconds()) {
                        Ok(()) => {
                            failing = false;
                            state.until.store(lease.expires().saturating_sub(margin), Ordering::SeqCst);
                        }
                        Err(inkboard_storage::StorageError::Conflict(_)) => {
                            if !state.lost.swap(true, Ordering::SeqCst) {
                                say("mirror: another server took over this copy: stopping, nothing more is copied");
                                stop.store(true, Ordering::SeqCst);
                            }
                        }
                        Err(e) => {
                            if !failing {
                                say(&format!("mirror: cannot renew the right to work on the copy: {e}"));
                            }
                            failing = true;
                            // soon again: what is left of the right is short
                            next = Instant::now() + RENEW_AGAIN;
                        }
                    }
                }
                lease
            }
        });
        Self { state, renewing }
    }

    /// Gives the right back if it is still ours, so that another server need not wait for it to end.
    fn give_back(self) {
        self.state.done.store(true, Ordering::SeqCst);
        if !self.state.wait(&self.renewing) || !self.state.sure() {
            return;
        }
        if let Ok(lease) = self.renewing.join()
            && let Err(e) = lease.release()
        {
            say(&format!("mirror: the right to work on the copy was not given back ({e}): it ends by itself"));
        }
    }
}

/// The copy going on beside the server.
struct Mirroring {
    right: Right,
    saved: Arc<AtomicBool>,
    copying: JoinHandle<()>,
}

/// Copies the folder to its mirror every `copy_every` until `stop`, then one last time when [`Mirroring::finish`] says the boards are
/// written. Nothing is written to the copy once the right is no longer sure.
fn run_mirror(mut mirror: Mirror, right: Right, copy_every: Duration, stop: Arc<AtomicBool>) -> Mirroring {
    let saved = Arc::new(AtomicBool::new(false));
    let copying = std::thread::spawn({
        let (state, saved) = (right.state.clone(), saved.clone());
        move || {
            let mut last_copy = Instant::now();
            while state.sure() {
                std::thread::sleep(TURN * 5);
                let last = saved.load(Ordering::SeqCst);
                if !last && (stop.load(Ordering::SeqCst) || last_copy.elapsed() < copy_every) {
                    continue;
                }
                last_copy = Instant::now();
                match mirror.push_while(&|| state.sure()) {
                    Ok(report) => say_report(if last { "stop" } else { "copy" }, &report),
                    Err(e) => say(&format!("mirror: the folder cannot be read: {e}")),
                }
                if last {
                    break;
                }
            }
        }
    });
    Mirroring { right, saved, copying }
}

impl Mirroring {
    /// The last copy, then the right is given back. Neither is waited for once the right is no longer sure.
    fn finish(self) {
        self.saved.store(true, Ordering::SeqCst);
        if !self.right.state.wait(&self.copying) {
            say("mirror: the last copy was not made: the right to work on the copy is no longer sure");
            return;
        }
        self.right.give_back();
    }
}

fn serve_folder(args: &Serve, dir: &Path, new_links: &[String]) -> Result<()> {
    if args.create {
        bail!("--create is for one board: put .inkboard files in the folder instead");
    }
    let revoke = revocation(args.all, new_links)?;
    // first: a home page that cannot be protected starts nothing and writes nothing
    let page = prepare_page(args, dir)?;
    let stop = Arc::new(AtomicBool::new(false));
    watch_for_stop(stop.clone())?;
    // the right to work on the copy comes first: nothing is read from it or written to it before
    let mut mirror = None;
    if let Some(to) = args.mirror.as_deref() {
        let remote = open_remote(args, to, dir)?;
        let Some(lease) = take_the_copy(&remote, args.mirror_lease_seconds, &stop)? else { return Ok(()) };
        // kept from now on: reading a large copy may take longer than the right lasts
        let renew_every = Duration::from_secs(args.mirror_lease_seconds / 3).min(MIRROR_EVERY);
        let right = Right::keep(lease, args.mirror_lease_seconds, renew_every, stop.clone());
        let mut copy = Mirror::new(dir, Box::new(remote)).map_err(|e| anyhow!("{e}"))?.remembering(to);
        let report = copy.pull().map_err(|e| anyhow!("the mirror cannot be read, so the folder is not served: {e}"))?;
        say_report("start", &report);
        if !right.state.sure() {
            bail!("the right to work on the copy was lost while it was read, so the folder is not served");
        }
        mirror = Some((copy, right));
    }
    let mut folder = Folder::open(dir)?;
    if let Some(which) = &revoke {
        // a revocation holds even if this start fails afterwards
        for line in folder.new_links(which)? {
            say(&line);
        }
    }
    if let Some(url) = &args.relay {
        RelaySetting::custom([url])?;
        folder.state.relay = Some(url.clone());
    }

    let (listener, addr, relay) = open_network(folder.state.identity, folder.state.relay.as_deref())?;
    // written by the start below, so only now that the network is up
    folder.state.relay.get_or_insert_with(|| relay.clone());
    folder.state.starts = folder.state.starts.saturating_add(1);
    let address = if args.hide_addresses { without_direct_addresses(&addr) } else { addr };
    // behind a public address, the browser links open the client served here
    let served_client = page.as_ref().and_then(|(_, s)| s.web.as_ref().and(s.rules.public_origin()).map(|origin| format!("{origin}/app/")));
    let options = FolderOptions {
        name: args.name.clone(),
        max_guests: args.max_guests,
        max_boards: args.max_boards.map_or(DEFAULT_MAX_BOARDS, NonZeroUsize::get),
        address,
        web_page: served_client.unwrap_or_else(|| args.web_page.clone()),
        wall: WallClock::system(),
        entropy_seed: None,
    };

    let clock = Instant::now();
    let now = || u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (mut server, log) = FolderServer::start(folder, options, Box::new(listener), now())?;
    say(&format!("serving the boards of {} through {relay}", dir.display()));
    for line in log {
        say(&line);
    }
    if args.agent
        && let Some(link) = open_agent(&folder_discovery(dir))
    {
        server.attach_agent(link);
    }
    let page = page.map(|(listener, settings)| open_page(listener, settings)).transpose()?;
    let mirroring = mirror.map(|(copy, right)| run_mirror(copy, right, MIRROR_EVERY, stop.clone()));
    while !stop.load(Ordering::SeqCst) {
        show(&mut server, args.show_links);
        turn(|| {
            let mut log = page.as_ref().map_or_else(Vec::new, |(_, calls)| calls.serve(&mut server));
            log.extend(server.step(now()));
            log
        });
        std::thread::sleep(TURN);
    }
    // the port closes first: nothing more is asked while the boards are saved
    drop(page);

    say("stopping");
    let (log, result) = server.shutdown(now());
    for line in log {
        say(&line);
    }
    result.map_err(|why| anyhow!("not everything could be saved: {why}"))?;
    // the boards are written now: the last copy
    if let Some(mirroring) = mirroring {
        mirroring.finish();
    }
    say("stopped");
    Ok(())
}

/// A key of the environment, under its own name or the one the S3 tools use.
fn s3_env(own: &str, usual: &str) -> Option<String> {
    [own, usual].iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
}

fn open_bucket(args: &Serve, url: &str) -> Result<Box<dyn Storage>> {
    let rest = url.strip_prefix("s3://").unwrap_or_default();
    let (bucket, prefix) = rest.split_once('/').unwrap_or((rest, ""));
    if bucket.is_empty() {
        bail!("--mirror s3://BUCKET/PREFIX: the bucket is missing");
    }
    let prefix = if prefix.is_empty() || prefix.ends_with('/') { prefix.to_owned() } else { format!("{prefix}/") };
    let endpoint = args
        .s3_endpoint
        .clone()
        .or_else(|| std::env::var("INKBOARD_S3_ENDPOINT").ok().filter(|v| !v.is_empty()))
        .context("--mirror s3://...: give the address of the service with --s3-endpoint (or INKBOARD_S3_ENDPOINT)")?;
    let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"].iter().any(|h| endpoint.starts_with(h));
    if !endpoint.starts_with("https://") && !local {
        bail!("--s3-endpoint must be an https:// address (http:// is for a service on this machine)");
    }
    let key = |own, usual, what| s3_env(own, usual).with_context(|| format!("--mirror s3://...: {what} is missing from the environment ({own})"));
    let settings = S3Settings {
        endpoint,
        region: args.s3_region.clone(),
        bucket: bucket.to_owned(),
        prefix,
        access_key: key("INKBOARD_S3_ACCESS_KEY_ID", "AWS_ACCESS_KEY_ID", "the access key")?,
        secret_key: key("INKBOARD_S3_SECRET_ACCESS_KEY", "AWS_SECRET_ACCESS_KEY", "the secret key")?,
    };
    Ok(Box::new(S3::new(settings).map_err(|e| anyhow!("{e}"))?))
}

fn open_remote(args: &Serve, to: &str, dir: &Path) -> Result<Arc<dyn Storage>> {
    Ok(if to.starts_with("s3://") {
        Arc::from(open_bucket(args, to)?)
    } else if to.contains("://") {
        bail!("--mirror takes a folder or an s3://bucket/prefix address");
    } else {
        let (to, from) = (Path::new(to).canonicalize().with_context(|| format!("cannot open the mirror {to}"))?, dir.canonicalize()?);
        if to.starts_with(&from) || from.starts_with(&to) {
            bail!("the mirror and the served folder must be two separate folders");
        }
        Arc::new(LocalFolder::new(&to).map_err(|e| anyhow!("{e}"))?)
    })
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve(&args),
        Command::Restore(args) => restore(&args),
        Command::McpToken => {
            println!("{}", random_token(&mut OsEntropy)?);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkboard_storage::{Condition, Memory};

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(tag: &str) -> (Dir, Arc<Memory>, Mirror, Lease) {
        let dir = Dir(std::env::temp_dir().join(format!("inkboard-mirror-thread-{tag}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).unwrap();
        let remote = Arc::new(Memory::new());
        let lease = Lease::acquire(remote.clone(), LEASE_NAME, "me", 6, wall_seconds()).unwrap().unwrap();
        let mirror = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap();
        (dir, remote, mirror, lease)
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what}");
    }

    fn start(mirror: Mirror, lease: Lease, stop: &Arc<AtomicBool>) -> Mirroring {
        let right = Right::keep(lease, 6, Duration::from_millis(100), stop.clone());
        run_mirror(mirror, right, Duration::from_millis(100), stop.clone())
    }

    /// `finish` must come back even when the storage does not answer.
    fn finish(mirroring: Mirroring) {
        let thread = std::thread::spawn(move || mirroring.finish());
        wait_for("the end of the mirror waits for a storage that does not answer", || thread.is_finished());
        thread.join().unwrap();
    }

    #[test]
    fn what_changes_is_copied_and_the_right_is_given_back_after_a_last_copy() {
        let (dir, remote, mirror, lease) = setup("copy");
        let stop = Arc::new(AtomicBool::new(false));
        let mirroring = start(mirror, lease, &stop);
        std::fs::write(dir.0.join("A.inkboard"), "a").unwrap();
        wait_for("the board was not copied", || remote.get("A.inkboard").is_ok());
        stop.store(true, Ordering::SeqCst);
        // written while the server stops: after the stop, before the end
        std::fs::write(dir.0.join("B.inkboard"), "b").unwrap();
        finish(mirroring);
        assert!(remote.get("B.inkboard").is_ok(), "the last copy");
        assert!(remote.get(LEASE_NAME).is_err(), "released: another server need not wait");
    }

    #[test]
    fn a_server_that_lost_the_copy_stops_and_copies_nothing_more() {
        let (dir, remote, mirror, lease) = setup("lost");
        let stop = Arc::new(AtomicBool::new(false));
        let mirroring = start(mirror, lease, &stop);
        // another server took over
        remote
            .put(
                LEASE_NAME,
                b"inkboard-lease 1
owner: other
expires: 99999999999
",
                &Condition::Any,
            )
            .unwrap();
        wait_for("the server was not told to stop", || stop.load(Ordering::SeqCst));
        std::fs::write(dir.0.join("B.inkboard"), "b").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        finish(mirroring);
        assert!(remote.get("B.inkboard").is_err(), "nothing copied after the loss");
        assert!(remote.get(LEASE_NAME).is_ok(), "nothing is given back that is not ours");
    }

    /// A storage that no longer answers for the names starting with a prefix: the calls hang until it is let go.
    #[derive(Debug)]
    struct Hanging {
        inner: Arc<Memory>,
        hung: std::sync::Mutex<Option<&'static str>>,
    }

    impl Hanging {
        fn wait(&self, name: &str) {
            while self.hung.lock().unwrap().is_some_and(|p| name.starts_with(p)) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    impl Storage for Hanging {
        fn list(&self, prefix: &str) -> Result<Vec<inkboard_storage::Entry>, inkboard_storage::StorageError> {
            self.inner.list(prefix)
        }
        fn get(&self, name: &str) -> Result<inkboard_storage::Stored, inkboard_storage::StorageError> {
            self.wait(name);
            self.inner.get(name)
        }
        fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<inkboard_storage::Version, inkboard_storage::StorageError> {
            self.wait(name);
            self.inner.put(name, bytes, cond)
        }
        fn delete(&self, name: &str, if_version: Option<&inkboard_storage::Version>) -> Result<(), inkboard_storage::StorageError> {
            self.wait(name);
            self.inner.delete(name, if_version)
        }
    }

    fn hanging(tag: &str) -> (Dir, Arc<Hanging>, Mirror, Lease) {
        let (dir, remote, _, lease) = setup(tag);
        lease.release().unwrap();
        let remote = Arc::new(Hanging { inner: remote, hung: std::sync::Mutex::new(None) });
        let lease = Lease::acquire(remote.clone(), LEASE_NAME, "me", 6, wall_seconds()).unwrap().unwrap();
        let mirror = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap();
        (dir, remote, mirror, lease)
    }

    #[test]
    fn a_server_whose_renewal_hangs_stops_before_the_right_ends() {
        let (_dir, remote, mirror, lease) = hanging("hung-renewal");
        let ends = lease.expires();
        *remote.hung.lock().unwrap() = Some("");
        let stop = Arc::new(AtomicBool::new(false));
        let mirroring = start(mirror, lease, &stop);
        wait_for("the server was not told to stop", || stop.load(Ordering::SeqCst));
        assert!(wall_seconds() < ends, "stopped while another server cannot have taken over yet");
        finish(mirroring);
        *remote.hung.lock().unwrap() = None;
    }

    #[test]
    fn a_long_copy_does_not_let_the_right_end() {
        let (dir, remote, mirror, lease) = hanging("long-copy");
        std::fs::write(dir.0.join("A.inkboard"), "a").unwrap();
        *remote.hung.lock().unwrap() = Some("A");
        let stop = Arc::new(AtomicBool::new(false));
        let mirroring = start(mirror, lease, &stop);
        std::thread::sleep(Duration::from_secs(8));
        let other = Lease::acquire(remote.clone(), LEASE_NAME, "other", 6, wall_seconds()).unwrap();
        assert!(other.is_err(), "still renewed while a board takes longer than the lease to be copied");
        assert!(!stop.load(Ordering::SeqCst));
        stop.store(true, Ordering::SeqCst);
        *remote.hung.lock().unwrap() = None;
        finish(mirroring);
        assert!(remote.get("A.inkboard").is_ok());
        assert!(remote.get(LEASE_NAME).is_err(), "given back");
    }

    #[test]
    fn a_server_waits_for_a_held_copy_and_takes_it_when_it_is_released() {
        let remote = Arc::new(Memory::new());
        let held = Lease::acquire(remote.clone(), LEASE_NAME, "first", 600, wall_seconds()).unwrap().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let shared: Arc<dyn Storage> = remote.clone();
        let waiting = std::thread::spawn({
            let stop = stop.clone();
            move || take_the_copy(&shared, 600, &stop).unwrap()
        });
        std::thread::sleep(Duration::from_millis(400));
        assert!(!waiting.is_finished(), "still waiting while the other holds it");
        held.release().unwrap();
        assert!(waiting.join().unwrap().is_some(), "taken once released");
    }

    #[test]
    fn waiting_ends_when_the_server_is_told_to_stop() {
        let remote = Arc::new(Memory::new());
        let _held = Lease::acquire(remote.clone(), LEASE_NAME, "first", 600, wall_seconds()).unwrap().unwrap();
        let stop = Arc::new(AtomicBool::new(true));
        let shared: Arc<dyn Storage> = remote;
        assert!(take_the_copy(&shared, 600, &stop).unwrap().is_none());
    }
}
