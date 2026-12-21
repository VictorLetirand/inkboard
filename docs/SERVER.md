# Serving a board without a screen

*Version française : [fr/SERVER.md](fr/SERVER.md)*

`inkboard-server` serves one `.inkboard` file, or [every board of a folder](#a-whole-folder), as [shared sessions](SHARING.md) on a
machine that has no screen. Guests join with the usual links, from a browser or from the application, and the files are saved as they
work. There is nobody to accept them.

> **Status.** New and little used. It is built from the source or with Docker; there is no published binary or image.

## Run it

```bash
cargo run --release -p inkboard-server -- serve plan.inkboard --create
```

The links are written to `plan.inkboard.links` (add `--show-links` to also print them). Stop with Ctrl+C, SIGTERM or by closing the terminal (on Windows also Ctrl+Break): guests are told,
the board is saved, the network is closed.

A server started by a program that disabled Ctrl+C for it (on Windows, for instance in a new process group) ignores Ctrl+C: stop it
another way, such as Ctrl+Break or closing its window, or SIGTERM elsewhere.

With Docker:

```bash
docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
docker run -d --name board -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
```

The container runs as user 10001, which must be able to write in the mounted folder.

## A whole folder

```bash
cargo run --release -p inkboard-server -- serve boards/
```

Give a folder instead of a file and one process serves every board in it. All boards share the server's network identity and relay;
each has its own link keys, links (`<name>.inkboard.links`), guests, file and lock. The links work with the same application and web
page as before. Lines of the log about a board start with its name, as in `[plan] saved ...`. With Docker:

```bash
docker run -d --name boards -v "$PWD/boards:/data" inkboard-server serve /data
```

**Which files.** The ordinary `.inkboard` files of the folder itself: no sub-folder, no symbolic link. The board's name is the file
name without `.inkboard`; spaces and accents are fine. It has 1 to 100 characters, none of `\ / : * ? " < > |`, no control or invisible
character (and no space other than the plain one), no dot or space at its start or end, and is not a name Windows reserves (`CON`,
`NUL`, `COM1`..., also before a dot: `con.old`). Two names that differ only by case count as one. The composed and decomposed forms of
an accented letter (macOS may produce either) count as two different names. A file that is refused is reported once in the log.

**While it runs.** The folder is looked at every 5 seconds.

- A new file is served, with new keys and links. The server does not make boards by itself: `--create` is for one file.
- A removed file stops its board and its guests are told. Changes not yet written go to
  `.inkboard-server/removed/<name>-<date>.inkboard` (date in universal time), never back into the folder.
- Renaming is removing and adding: the board gets new links.
- **The links of a removed board end after 5 minutes.** A file that is back sooner (a synchronization tool replacing it, a file moved
  away and back) keeps its links. After 5 minutes the server removes `<name>.inkboard.serve` and `<name>.inkboard.links` and says so in
  the log; a file given that name later gets new links. Until then, a file of that name, whatever it holds, opens to the former links.
  The `.serve` file notes since when the board is missing, so restarting the server neither restarts nor skips the delay; a board found
  missing at start with nothing noted is counted from that start. After a start, the server also waits to have seen the board missing
  for a minute itself, however long the noted absence is.
  A board turned into a folder or into a symbolic link counts as missing. Moving a board out *together with* its `.serve` file and back
  keeps its links, however long it was away: there is then nothing for the server to count.
- **Limits of that rule.** What happens while the server is stopped cannot be seen: a board removed and put back, or replaced by another
  file of the same name, while the server is stopped keeps its links, even if it was missing when the server stopped. To end links at
  once, stop the server and delete `<name>.inkboard.serve`. While the server runs, setting the machine's clock changes nothing. The time
  spent stopped is read from that clock: set back, none of it is counted; set forwards in between, links of a missing board can end
  after the one minute the server has seen for itself.
- A board is read when its first guest arrives and then stays in memory until the server stops. A damaged file, or one from a newer
  version, is therefore reported at that moment; its guests only see that the server cannot be reached, and the other boards go on. It
  is read again once its size or modification time changes, not for every guest who tries.
- If another program changes a board file, the copy saved beside it (`<name>.conflict-<number>.inkboard`) is not served while this
  server runs. After a restart it is a board of the folder like any other.

**Limits of a folder.** At most `--max-boards` boards (50), taken in the order of their names; the others are reported and wait for a
place. `--max-guests` and the quotas of guests apply to each board. At most 64 connections at a time may be waiting to say which board
they want, for 5 seconds each; when all those places are taken, a newcomer takes that of one of them, chosen at random. This limits
what a stranger can hold, not what a large flood can disturb.

**Refused boards.** One server only serves a folder, and a board served by `serve <file>` is not served by the folder at the same time,
nor the other way round. A `.serve` file records the board it was made for: copied to another board, or renamed along with its board,
it is refused, and the log says to delete it so that new links are made. Two boards whose files hold the same keys are never both
served. A `.serve` file written by `serve <file>` is not taken over: the board is not served and the file is left as it is; delete it to make new
links. Conversely, `serve <file>` refuses the `.serve` file of a folder.

**New links.** Stop the server, then start it with `--new-links <name>` (repeat it for several boards) or `--new-links --all`. Deleting a
`.serve` file while the server runs revokes nothing. A board's name may hold characters your shell reads as commands, such as `$` or a
backtick: put it between single quotes, never double quotes (a name that holds an apostrophe needs your shell's own way of writing
it). The `.links` files give no ready-made command for that reason.

## An agent on the server (`--agent`)

An MCP agent running **on the same machine** can draw on the served boards with the usual [`inkboard-mcp`](MCP.md) program and its
usual tools. Guests see its changes as they happen, and where it works. Nothing of this exists without `--agent`: no port is opened.

```bash
inkboard-server serve boards/ --agent
```

Then configure the agent's MCP client with the command `inkboard-mcp` and the arguments

```
--root boards/ --live-file boards/.inkboard-server.live.json
```

For one board, `serve plan.inkboard --agent` publishes `plan.inkboard.live.json`. The server says which file at start. Without
`--live-file`, `inkboard-mcp` talks to the application, not to the server. With Docker the agent runs inside the container (the port is
never published):

```bash
docker run -d --name boards -v "$PWD/boards:/data" inkboard-server serve /data --agent
docker exec -i boards inkboard-mcp --root /data --live-file /data/.inkboard-server.live.json
```

**Which board.** `path` names it. For a folder it is required; for one board it is optional. A path in the served folder that is not
served (refused name, over `--max-boards`, in a sub-folder, missing) is an error. A path outside the folder is handled by
`inkboard-mcp` itself on the file, within `--root`. The server only takes absolute paths: run `inkboard-mcp` with `--root`.

**What it does.** The agent writes as the host. A guest's undo only takes back that guest's own changes, and leaves alone what the agent
changed afterwards. The agent has no undo of its own: going back means a [restore point](#restore-points). Changes are saved like
those of guests (`save_board` writes at once). The log says `agent: <tool> on <board>`, never an argument, a text or the token.

**What guests wrote is untrusted.** Anyone with a link can put text on a board, including text meant to make the agent read or overwrite
files. Every answer of the server therefore carries `untrusted_text`, and objects last changed by a guest of the running session carry
`author`. The server always refuses `export`, `add_image` and `render` with `output`; `render` without `output` works. In the served
folder the agent may create a new `.inkboard` board (served within 5 seconds) but never overwrite a file. These rules only bind the
Inkboard tools: an agent that also has a shell or file tools is not restrained by them. Do not give it more than it needs.

**Who can reach it.** The port is on `127.0.0.1`: every account of the machine can connect to it, and only the token protects it. The
token is new at each start and is in the discovery file, readable by its owner only on Linux and macOS (on Windows the rights of the
folder apply). The file is removed when the server stops; after a crash a stale one remains, which the next start with `--agent`
replaces. After three wrong tokens each further one waits a second, and the log mentions them at most once a minute.

**One call at a time.** The server runs one call per turn of its loop, and **nothing else is served while a call runs**: a very large
`render` or `batch` makes the guests of every board wait. A call that cannot be answered in 29 seconds gets "the server is busy". A turn
longer than 2 seconds is logged.

## Restore points

With `--agent`, the server keeps a copy of a board before the agent changes it: before the first change of a session (a session ends
after ten minutes without a change from the agent) and before any call that deletes something. If the copy cannot be written, the call is
refused and nothing changes. The 20 newest are kept per board, in `.inkboard-server/restore/` beside the board; while a session lasts
the copy it started from is not removed to make room.

To list them, or to put one back **with the server stopped**:

```bash
inkboard-server restore boards/plan.inkboard
inkboard-server restore boards/plan.inkboard auto-001800000000-000.inkboard.json
```

A restore replaces the whole board, **including what guests did after the point**. What the file held is first kept as a new point (or, if
it could not be read, as a `damaged-...` file beside the points), so a restore can be taken back. Points are found by the absolute path
of the board: name it as it was served. After moving or renaming a folder or a board, its former points stay on disk but are no longer
listed for it.

## Options

| Option | Effect |
|---|---|
| `--create` | make an empty board when the file does not exist |
| `--name <name>` | name shown in the list of participants (default `Server`) |
| `--max-guests <n>` | guests present at once on a board (default 10) |
| `--max-boards <n>` | folder only: boards served at once (default 50) |
| `--mirror <folder>` | folder only: keeps a copy of the folder in another folder (a mounted disk or bucket), see "A copy elsewhere" |
| `--relay <url>` | relay to use, remembered for the next starts |
| `--hide-addresses` | leave the server's IP addresses out of the links |
| `--new-links` | new link keys: the links given so far stop working. For a folder: `--new-links <name>` or `--new-links --all` |
| `--show-links` | also print the links |
| `--web-page <url>` | page the browser links open |
| `--agent` | let an agent on this machine draw, through `inkboard-mcp` ([above](#an-agent-on-the-server---agent)) |
| `--http [address:port]` | folder only: [the home page](#the-home-page---http) (default `127.0.0.1:8090`) |
| `--password-file <file>` | password of the home page (otherwise `INKBOARD_PASSWORD`) |
| `--public-url <https://...>` | address browsers reach the home page at, through a proxy |
| `--plain-http` | let the home page listen beyond this machine without HTTPS |
| `--allow-host <name>` | another name the home page answers to |
| `--web-dir <folder>` | built web client to serve at `/app/` |
| `--max-import-mb <n>` | largest file the home page imports (default 32, at most 256) |
| `--mcp-http` | folder only: [a remote agent](#a-remote-agent---mcp-http) at `/mcp` of the home page |
| `--mcp-token-file <file>` | its token (32 characters or more, not the password of the page) |
| `--mcp-read-only` | the remote agent may only look and render |

## The home page (`--http`)

For a served folder, a web page can list the boards (with the document name of those in memory and the guests connected), create and
import boards, show the links of a board and make new ones. Without `--http` nothing of it exists and no port is opened. It is refused
for a single file.

```bash
printf '%s\n' 'a long password of yours' > password.txt && chmod 600 password.txt
inkboard-server serve boards/ --http --password-file password.txt     # http://127.0.0.1:8090/
```

`--http 127.0.0.1:9000` chooses another address. The page never starts without a password of **12 characters or more**, read once:

- from `--password-file <file>` (recommended; the end of line is left out), or
- from the `INKBOARD_PASSWORD` variable, which **stays in the environment of the process**: other tools of the same account, or
  `docker inspect`, can read it there.

To change it, restart the server (every session ends).

**What it does.** Create (same names as the files of a folder, never one already taken, case ignored). Import a `.inkboard` file of at
most `--max-import-mb` (32): it must be a board this version reads, it is **written again** from what the server understood of it, and
it never replaces a file. Links: the four links of a board, shown only in that answer. New links: after a confirmation, as
`--new-links` does, at once; guests already in stay. **What it cannot do, on purpose:** delete, rename or overwrite a board, download
its content, read the log, change the password or an option. To delete a board, remove its file from the folder.

### The web client (`--web-dir`)

`--web-dir <folder>` serves the [web client](WEB.md) at `/app/`, to **everybody who reaches the port, without the password**: guests
only have a link. Build it with `scripts/build_web.sh` (or `.ps1`); the folder is `crates/inkboard-app/web/dist`. The build writes
`inkboard-version.txt` there, and the server refuses to start with a client of another version. The links page then offers "Open here".
With `--public-url` as well, the browser links (of the page and of the `.links` files) open `<public-url>/app/`; otherwise they keep
using `--web-page`. No directory is listed and no symbolic link is followed. Compression is left to a proxy. Everything in that folder is public: the server refuses to start when the served folder or the
password file is inside it.

### Behind a proxy, or on the local network

The page speaks plain HTTP. It listens on this machine only unless you say how it is protected:

- **A reverse proxy with HTTPS** (recommended): `--public-url https://boards.example`. The cookie is then `Secure`, and actions are
  only accepted from that address. The proxy must pass the `Host` header on unchanged (nginx: `proxy_set_header Host $host;` and `proxy_http_version 1.1;`), serve
  the page at the root of its name (no sub-path), and is the place for HSTS.
- **Plain HTTP on a network you accept to expose it to:** `--plain-http`, for example
  `--http 192.168.1.5:8090 --plain-http`. **Whoever listens to that network reads the password, the session and the links.** The server
  says so at start and on every page.

The server only answers to `127.0.0.1`, `localhost` and `[::1]` with its port, to the address it listens on and to the host of
`--public-url`; anything else gets status 421 (this stops DNS rebinding). Add other names with `--allow-host nas.local` (may be
repeated).

### With Docker

The image holds the web client in `/usr/share/inkboard/web`. In the container the page must listen on `0.0.0.0`, which asks for
`--plain-http` or `--public-url`; **publish the port on the loopback of the host only** (`-p 8090:8090` would publish it on every
interface):

```bash
docker run -d --name boards -p 127.0.0.1:8090:8090 -v "$PWD/boards:/data" \
  -v "$PWD/password.txt:/run/secrets/inkboard_password:ro" inkboard-server \
  serve /data --http 0.0.0.0:8090 --plain-http --password-file /run/secrets/inkboard_password \
  --web-dir /usr/share/inkboard/web
```

The warning about HTTPS is shown here too: the server cannot know that the port is only published locally. The file must be readable
by user 10001. If you publish another port (`-p 127.0.0.1:9000:8090`), add `--allow-host 127.0.0.1:9000`. Behind a proxy with HTTPS,
use `--public-url` in place of `--plain-http`.

### What the home page protects, and what it does not

It protects the registry against: somebody who reaches the port without the password; another web site open in your browser (every
action needs its `Origin` and a token of your session; the cookie is `HttpOnly` and `SameSite=Strict`; the page cannot be framed);
DNS rebinding; a board or document name that holds markup. Sessions end after 8 hours without a request, after 7 days at most, when
you log out, or when the server restarts; 16 at most.

**Tries are limited for everybody at once** (not per address, which a proxy hides): after 5 failures within a minute each try waits a
second, after 20 every login is refused for 5 minutes. Somebody can therefore keep you from logging in, though never close the boards;
sessions already open go on.

It does **not** protect against:

- anyone who listens to the network when there is no HTTPS;
- **another program serving on the same host name**: browsers send a cookie to every port of a host. With the page on `127.0.0.1`,
  another account of the machine that runs a web server on another port and gets your browser to visit it receives the session cookie
  and can use it. On a shared machine, log out when done, or put the page behind a name of its own;
- someone who holds the port busy: 32 connections at once, one request per connection, headers of 16 KiB within 10 seconds, a
  request within 60 seconds (an import, 120). A very slow download of the client from `/app/` is cut by the same limit; a proxy that
  buffers avoids it;
- a flaw in the web client: it comes from the same origin as the home page, and no strict content policy restricts it yet. The risk is
  low (boards are drawn on a canvas, never as HTML);
- a compromised machine, proxy or browser.

**Log.** Each request is a line `http: <address> <method> <path> <status>`, each refused login and each action one more, with the
board's name. Never a password, a session, a link or anything of a board. Behind a proxy the address is the proxy's. Requests too
malformed to be read are answered by the HTTP library itself, without the page's headers and without a line.

## A remote agent (`--mcp-http`)

An AI client on **another machine** can draw on the boards of a served folder through `/mcp` of the home page ([MCP](https://modelcontextprotocol.io)
over HTTP, answers in JSON only). It needs `--http`, a folder, and a token. Without `--mcp-http`, `/mcp` does not exist (status 404, like
any page that is not there).

> **The token gives write access to every board of the folder.** Anyone who holds a link to a board can write on it, and a text written
> by a guest may try to manipulate the agent (prompt injection): answers that show a board mark what guests wrote as untrusted, but the
> client and its model decide what to do with it. Give the token to the one client you mean to, serve with `--mcp-read-only` when
> drawing is not needed, and keep restore points in mind (below).

```bash
inkboard-server mcp-token > mcp-token.txt && chmod 600 mcp-token.txt        # 32 random bytes, as text
inkboard-server serve boards/ --http --password-file password.txt \
  --mcp-http --mcp-token-file mcp-token.txt                                  # add --mcp-read-only to only look
```

- **The token** is read once from the file (`--mcp-token-file`, there is no environment variable and no argument): 32 characters or
  more, visible ASCII, and **not the password of the page** (the server refuses to start if they are equal). To change it, replace the
  file and restart; to withdraw the access, restart without `--mcp-http`.
- **Beyond this machine** the rules of the page apply: `--public-url https://...` behind a proxy with HTTPS (recommended, the token
  travels in a header) or `--plain-http`; otherwise the server does not start, and nothing is written before that.
- **Boards are named, never reached by a path.** `path` is `Plan` or `Plan.inkboard`; a separator, `..`, a drive letter or any other
  extension is refused. The agent has no access to the files of the machine: no `export`, no `add_image`, no `render` with `output`
  (`render` without it returns a picture), no `save_board` (the server saves). They are not listed, and refused if called.
  `create_board` makes a new empty board by name and never replaces one. With `--mcp-read-only` only the tools that look are listed
  and accepted.
- **Same protections as the local agent**: the call runs where `--agent`'s do, a restore point is written before the first change of a
  session and before anything is deleted ([restore points](#restore-points)), and what guests wrote is marked untrusted. `--agent` and
  `--mcp-http` are independent and can both be on.
- **Protocol.** `POST /mcp` with `Authorization: Bearer <token>` and `Content-Type: application/json`: `initialize`,
  `notifications/initialized`, `ping`, `tools/list`, `tools/call`; any other method is "method not found". No batch, no event stream
  (`GET` and `DELETE` give 405), no session, nothing kept open.
- **What protects it.** The token on every request, compared in constant time (else 401, with no detail). No cookie is read, and a
  request that carries an `Origin` header (that is, from a web page) is refused with 403: no browser can call it. The `Host` check of the
  page applies. Failed tries are limited like the page's, with **their own count**: closing `/mcp` does not close the page, nor the
  reverse. A block is global (anybody can bring one on), so **a valid token is accepted even during a block**; wrong or missing ones stay blocked. The body is read after the token is accepted, 8 MiB at most. One call runs at a time, through the queue the page uses; a
  second one gets "busy" (503) rather than waiting; the guests are never held by a slow connection.
- **Log.** `mcp: <tool> on <board>: ok` or `refused`, and the refused tries of the token. Never a token, an argument or a text. The agent is never told a path of the server in an error: it gets a generic message, and the detail is in the log.

Configuring a client (the exact form depends on the client; it must send the header on every request):

```json
{ "mcpServers": { "inkboard": {
    "type": "http", "url": "https://boards.example/mcp",
    "headers": { "Authorization": "Bearer <the content of mcp-token.txt>" } } } }
```

With Docker, add the options and the token file to the command of [the home page](#with-docker), for example
`-v "$PWD/mcp-token.txt:/run/secrets/inkboard_mcp_token:ro"` and `--mcp-http --mcp-token-file /run/secrets/inkboard_mcp_token`.
## A link is access

**Anyone who holds a link gets in, with the rights of that link** (edit or read-only). No approval, no password. Give links to people
you trust, and run `serve --new-links` to end the ones given so far. Revoking means restarting, and it ends every link of the board,
not one person's. The boards of a folder share one network identity: whoever holds the link of one knows how to reach the server, but
each board opens with its own keys only.

## Files beside the board

| File | Content |
|---|---|
| `<board>.serve` | the server's network identity, the two link keys, the relay. **Secret**: with it, anyone can pose as this server. Back it up if you want the links to survive a new machine. |
| `<board>.links` | the links, rewritten at each start. **Secret** as well. |
| `<board>.lock` | lets one server only serve a board |
| `<board>.live.json` | with `--agent`: port, token and process of the local server. **Secret**; removed at stop. |
| `.inkboard-server/restore/` | with `--agent`: restore points |

For a folder, `<name>.inkboard.serve` only holds the board's name, its two link keys, a counter and, while the board is missing, since
when. The folder gets:

| File | Content |
|---|---|
| `.inkboard-server.json` | the server's network identity, the relay, the number of starts. **Secret**: back it up with the `.serve` files. |
| `.inkboard-server.lock` | lets one server only serve the folder |
| `.inkboard-server/removed/` | unwritten changes of boards removed while served; the server never deletes them |
| `.inkboard-server.live.json` | with `--agent`: port, token and process of the local server. **Secret**; removed at stop. |
| `.inkboard-server/restore/` | with `--agent`: restore points; they stay when a board is removed |

On Linux and macOS the files holding secrets are readable by their owner only; on Windows the rights of the folder apply. The log never
holds a key, a link or anything of a board's content; it does show the names guests choose.

## What survives a restart

- The links given before are still accepted: same identity, same keys, same relay. Their text may differ after a restart, because it
  also lists the server's direct addresses, which change; the `.links` file holds the current one.
- The board, as last saved: about two seconds after changes stop, at the latest every ten seconds, and when the server stops.
- A guest that was connected when the server **stopped normally** is told the session ended; opening the link again rejoins.
- A guest connected when the server **crashed** reconnects by itself. Changes it had not sent are discarded, and it is told so.

If another program changes the board file while it is served, the server leaves that file alone and saves to
`<board>.conflict-<number>.inkboard` from then on.

## A copy elsewhere (`--mirror`)

`inkboard-server serve boards --mirror /mnt/copy` keeps the served folder and a second folder in step, so that the server can run on a machine
whose disk is thrown away (a container, a VM) and start again somewhere else without losing anything or changing its links.

- At the start, before serving, the files the copy holds and the served folder lacks are brought in: boards, link keys, and the server's
  identity (so the links given before still work). A file that exists on both sides with different content is **not** replaced: it is
  said, and left as it is on both sides. One exception: the served folder remembers what it saw at each pass (the file `.mirror-state`,
  never copied, bound to the destination), so a folder that was not changed since, started again after another server worked on the copy,
  takes the newer file of the copy instead of serving the old one. A file the copy no longer has, and that was not changed here since, is
  put aside in `.mirror-aside/` (never deleted). A file changed on both sides stays a conflict.
- Every ten seconds, and once more when the server stops, what changed in the served folder is copied to the mirror, and what was
  removed is removed from it. The lock files stay local. If the served folder is empty while the copy is not, nothing is removed from
  the copy (a disk that was not restored must not empty it).
- **Several servers on one copy: one works, the others wait.** Before anything is read from the copy, a server takes the right to work on it (a lease object, `leases/server`, taken and renewed by conditional writes). A second server started on the same copy says so and waits; when the first stops (it gives the right back) or dies (it is not renewed for `--mirror-lease-seconds`, 30 by default), the waiting server takes over: it fills its folder from the copy (boards, link keys and the identity, so **the links given before keep working**) and serves. A server that cannot renew the right for two thirds of that time stops serving, and one that finds another has taken over stops at once and copies nothing more. That gives a standby, a rolling update, and a machine that can be replaced.
- Take-over after a crash loses what the dead server had not copied yet (at most ten seconds of work). The clocks of the machines must agree to within a few seconds (the end of the lease is a time of day). With a *folder* as mirror the first claim is safe, but two waiting servers taking over an expired lease at the same instant are not (use a bucket).
- Not covered: **two servers serving different boards at the same time** from one copy. A link names one server (its address and identity), so a board would have to be reachable through a link that points to whichever server holds it; that needs a design of its own (see STORAGE_BACKENDS.md).
- If someone else changes a board of the copy meanwhile, the server notices (the version changed), says so, and
  leaves that board alone on both sides.
- **The copy holds the keys of the links** (as the folder does): keep the bucket private. Files made in a folder mirror are readable by their owner only on Linux and macOS.
- **A bucket** (S3-compatible: Cloudflare R2, AWS S3, MinIO): `--mirror s3://bucket/prefix --s3-endpoint https://<account>.r2.cloudflarestorage.com`, with the keys of a token limited to that bucket in the environment (`INKBOARD_S3_ACCESS_KEY_ID`, `INKBOARD_S3_SECRET_ACCESS_KEY`; `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` are read too). The keys are never taken from the command line and never printed. The region is `auto` (R2); `--s3-region` changes it. An `http://` address is accepted for a service on the same machine only.
- **Checked and not checked.** The requests are signed as in the AWS documentation (the published examples give the same signatures) and the whole is tested against a fake server of the calls it uses. It has **not** been run against a real R2 or S3 bucket yet: try it on an empty bucket first. A conditional delete is a check of the version then a delete (not atomic).
- The design, and what comes next (several servers on one bucket), is in [STORAGE_BACKENDS.md](STORAGE_BACKENDS.md).
- Nothing is changed for the MCP agent: it works on the served folder.

## Network

The server needs outgoing access to a relay: browsers only ever connect through one. By default the first start picks one of the public
relays of n0 and keeps it, because links name it; if it later cannot be reached, the server refuses to start and `--relay` chooses
another (the links then change). To run your own: [RELAY.md](RELAY.md). Traffic is encrypted between the server and each guest; the
relay cannot read it. The server itself holds the board in clear.

Links also carry the addresses of the server (public and local), so that guests can try a direct path: whoever holds a link learns
them. `--hide-addresses` leaves them out: guests then go through the relay, though a guest that gets connected may still learn them
when a direct path is set up.

No port has to be opened (`--agent` listens on `127.0.0.1` only, and so does `--http` unless told otherwise). Without `--web-dir` the
server serves no web client: browser links open the published page, which must speak the same version of the sharing protocol as the
server.

## Limits

- A folder serves its own files only, not those of sub-folders; a board, once read, stays in memory until the server stops.
- Guests cannot change locks: what is locked in the file stays locked while it is served.
- A guest cannot be removed one by one. Anybody with a link, even the read-only one, can take every free place and keep it; the only
  answer is `--new-links`, which ends both links.
- `--new-links` does not change the server's network identity: a former holder still knows how to knock. To change it too, remove
  `<board>.serve`, or `.inkboard-server.json` for a folder (every link changes).
- The log is not rotated. With Docker, set it, for example `--log-opt max-size=10m --log-opt max-file=3`.
