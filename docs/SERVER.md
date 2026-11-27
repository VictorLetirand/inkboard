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

## Options

| Option | Effect |
|---|---|
| `--create` | make an empty board when the file does not exist |
| `--name <name>` | name shown in the list of participants (default `Server`) |
| `--max-guests <n>` | guests present at once on a board (default 10) |
| `--max-boards <n>` | folder only: boards served at once (default 50) |
| `--relay <url>` | relay to use, remembered for the next starts |
| `--hide-addresses` | leave the server's IP addresses out of the links |
| `--new-links` | new link keys: the links given so far stop working. For a folder: `--new-links <name>` or `--new-links --all` |
| `--show-links` | also print the links |
| `--web-page <url>` | page the browser links open |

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

For a folder, `<name>.inkboard.serve` only holds the board's name, its two link keys, a counter and, while the board is missing, since
when. The folder gets:

| File | Content |
|---|---|
| `.inkboard-server.json` | the server's network identity, the relay, the number of starts. **Secret**: back it up with the `.serve` files. |
| `.inkboard-server.lock` | lets one server only serve the folder |
| `.inkboard-server/removed/` | unwritten changes of boards removed while served; the server never deletes them |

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

## Network

The server needs outgoing access to a relay: browsers only ever connect through one. By default the first start picks one of the public
relays of n0 and keeps it, because links name it; if it later cannot be reached, the server refuses to start and `--relay` chooses
another (the links then change). To run your own: [RELAY.md](RELAY.md). Traffic is encrypted between the server and each guest; the
relay cannot read it. The server itself holds the board in clear.

Links also carry the addresses of the server (public and local), so that guests can try a direct path: whoever holds a link learns
them. `--hide-addresses` leaves them out: guests then go through the relay, though a guest that gets connected may still learn them
when a direct path is set up.

No port has to be opened, and the server serves no web page: browser links open the published page, which must speak the same version
of the sharing protocol as the server.

## Limits

- A folder serves its own files only, not those of sub-folders; a board, once read, stays in memory until the server stops.
- Guests cannot change locks: what is locked in the file stays locked while it is served.
- A guest cannot be removed one by one. Anybody with a link, even the read-only one, can take every free place and keep it; the only
  answer is `--new-links`, which ends both links.
- `--new-links` does not change the server's network identity: a former holder still knows how to knock. To change it too, remove
  `<board>.serve`, or `.inkboard-server.json` for a folder (every link changes).
- The log is not rotated. With Docker, set it, for example `--log-opt max-size=10m --log-opt max-file=3`.
