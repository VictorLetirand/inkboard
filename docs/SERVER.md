# Serving a board without a screen

*Version française : [fr/SERVER.md](fr/SERVER.md)*

`inkboard-server` serves one `.inkboard` file as a [shared session](SHARING.md) on a machine that has no screen. Guests join with the
usual links, from a browser or from the application, and the file is saved as they work. There is nobody to accept them.

> **Status.** New and little used. It is built from the source or with Docker; there is no published binary or image.

## Run it

```bash
cargo run --release -p inkboard-server -- serve plan.inkboard --create
```

The links are written to `plan.inkboard.links` (add `--show-links` to also print them). Stop with Ctrl+C, SIGTERM or by closing the terminal (on Windows also Ctrl+Break): guests are told,
the board is saved, the network is closed.

With Docker:

```bash
docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
docker run -d --name board -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
```

The container runs as user 10001, which must be able to write in the mounted folder.

## Options

| Option | Effect |
|---|---|
| `--create` | make an empty board when the file does not exist |
| `--name <name>` | name shown in the list of participants (default `Server`) |
| `--max-guests <n>` | guests present at once (default 10) |
| `--relay <url>` | relay to use, remembered for the next starts |
| `--hide-addresses` | leave the server's IP addresses out of the links |
| `--new-links` | new link keys: the links given so far stop working |
| `--show-links` | also print the links |
| `--web-page <url>` | page the browser links open |

## A link is access

**Anyone who holds a link gets in, with the rights of that link** (edit or read-only). No approval, no password. Give links to people
you trust, and run `serve --new-links` to end the ones given so far. Revoking means restarting, and it ends every link, not one person's.

## Files beside the board

| File | Content |
|---|---|
| `<board>.serve` | the server's network identity, the two link keys, the relay. **Secret**: with it, anyone can pose as this server. Back it up if you want the links to survive a new machine. |
| `<board>.links` | the links, rewritten at each start. **Secret** as well. |
| `<board>.lock` | lets one server only serve a board |

On Linux and macOS the first two are readable by their owner only; on Windows the rights of the folder apply. The log never holds a
key, a link or anything of the board's content; it does show the names guests choose.

## What survives a restart

- The links: same identity, same keys, same relay.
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

- One board per server.
- Guests cannot change locks: what is locked in the file stays locked while it is served.
- A guest cannot be removed one by one. Anybody with a link, even the read-only one, can take every free place and keep it; the only
  answer is `--new-links`, which ends both links.
- `--new-links` does not change the server's network identity: a former holder still knows how to knock. To change it too, remove
  `<board>.serve` (every link changes).
- The log is not rotated. With Docker, set it, for example `--log-opt max-size=10m --log-opt max-file=3`.
