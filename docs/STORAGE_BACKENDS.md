# User story: boards on object storage (S3 / Cloudflare R2), target design

Status: proposal, nothing implemented. Written after a first read of `inkboard-server` (`folder.rs`, `main.rs`) and `inkboard-core::serial`. This is the complete target; the delivery order is at the end.

## Story

As someone who runs `inkboard-server` on throwaway machines (container, VM, serverless), I want the boards to live in an S3-compatible bucket (Cloudflare R2 first), so that:
- a server holds no durable disk: a restart, a redeploy or a move to another host loses nothing;
- several servers can serve the same boards (rolling update, standby, one per region) without ever corrupting them;
- nothing else changes for people and agents: same links, same web page, same `/mcp`.

## Today

The server serves a **folder**. Everything goes through `std::fs`: listing, `symlink_metadata` checks, atomic save (temp file then `rename`, `serial.rs`), `create_dir`, `remove_file`. Each board has sidecar files (`.serve` link keys, `.links`, `.lock`) and the folder has one lock (`.inkboard-server.lock`): one server per folder. No S3 client exists. A mounted bucket works but is slow, lock-less and unsafe with two servers.

## Target design

**1. A `Storage` trait** in a new crate `inkboard-storage` (the core stays free of I/O). Operations, all by name relative to the root:
`list(prefix) -> [{name, size, version}]`, `get(name) -> (bytes, version)`, `put(name, bytes, cond) -> version` with `cond` = `Any | IfAbsent | IfVersion(v)`, `delete(name, IfVersion?)`, `copy(from, to)`. `version` is an opaque string (ETag for S3; length + mtime + hash for the folder). Failures are typed: `NotFound`, `Conflict` (precondition failed), `Unavailable` (retry), `Denied`, `Corrupt`.

**2. Three implementations** behind it: `LocalFolder` (today's behaviour, same atomic rename, same refusal of symlinks and odd names), `S3` (SigV4, any S3-compatible endpoint, path or virtual-host style, R2 first; multipart above a threshold; server-side encryption left to the bucket), `Memory` (tests, fault injection: latency, errors, conflicts).

**3. Everything is an object.** Boards, `.serve`, `.links` and the board locks become objects under the same prefix; `folder.rs` talks to the trait only. `rename` of a board is `copy` + `delete` (S3 has no rename), ordered so that a crash leaves a duplicate, never a loss, and a repair pass at start removes the duplicate.

**4. Several writers, safely.**
- *Server lease*: each server registers `servers/<id>` (host, start time, expiry) and keeps it alive. It is information, not a lock.
- *Per-board optimistic concurrency*: every save is `put(..., IfVersion(v))`. On `Conflict` the server reloads the remote board; if the other change touches different objects it re-applies its own pending operations on top (the editor already applies operations, not whole documents), otherwise it keeps the remote version and tells the author (same message as a file changed on disk today). A board is never overwritten silently.
- *Live sessions*: the people editing one board must be on one server at a time (the relay and presence are in-memory). A board has a **home lease** (`leases/<board>`, `IfAbsent` then renewed with `IfVersion`, expiry a few seconds, fencing by version): the server that holds it runs the live session; another server that gets a request for that board answers with a redirect to the holder (or takes the lease over once it has expired). Checked: `docs/RELAY.md` says the relay is stateless and "the host's computer is still the server of the session", so the live session is held in the memory of one server and a home lease is needed.

**5. Speed hidden, nothing lost.** Reads go through a local cache revalidated by version. Writes are coalesced and delayed a little (a few seconds, configurable), with a small local journal so a crash between the user's edit and the upload is recovered at the next start. Failed uploads are retried with backoff; the server log, the home page and `/status` show what is pending and for how long; at shutdown pending writes are flushed (bounded wait, then reported). Changes made by other servers are seen by polling `list` (R2 has no cheap push), at an interval that adapts to activity.

**6. Heavy content separate (second stage of the format).** Images and imported PDF pages above a size are stored once as `assets/<sha256>` and referenced by the board, so a stroke does not re-upload megabytes and boards that share an image share the object. Needs a format version bump and a reader that still opens boards with embedded assets.

**7. Security.** Keys come from environment or a file (never from the command line, never logged, never in a board, link or error sent to an agent); one bucket-scoped token is enough; the bucket name and endpoint are not shown to agents or guests (same rule as local paths); HTTPS only unless `--allow-insecure-endpoint` (local test servers); object names are validated as folder names are today (no `..`, no odd characters).

**8. Operations.** `inkboard-server --storage s3://bucket/prefix --endpoint URL --region auto`; `ink storage copy <from> <to>` (local to bucket and back, with a check that everything arrived); `ink storage check` (credentials, listing, conditional write support, clock skew, repairs); metrics in `/status` (pending writes, last success, retries, conflicts, lease holder).

## Acceptance criteria

1. Same behaviour test suite passes on `LocalFolder`, `Memory` and `S3` (against the fake server); the folder mode is unchanged for users.
2. A crash at any point of a save or a rename leaves every board readable (tested by cutting the fake server at each request).
3. Two servers writing the same board never lose an edit silently; a lost conflict is reported to its author.
4. A board has at most one live session at a time across servers; when the holder dies another takes over within the lease time.
5. With the bucket unreachable for a few minutes, editing continues, nothing is lost, and everything reaches the bucket afterwards.
6. No key, endpoint or bucket name appears in any log line, page, board file, link or tool result (tested by scanning all outputs of a session with distinctive values).
7. `ink storage check` tells apart: bad keys, missing bucket, no conditional-write support, clock skew.

## MCP counterpart (the MCP follows every addition)

- Agents use the server's `/mcp`, which works on whatever the server stores; `list_boards` and `describe_board` hide the storage details.
- `inkboard-mcp` (local, stdio) gets `--storage` after the server has it, through the same trait, so `create_board` and friends work on a bucket too.
- Docs `docs/MCP.md` and `docs/fr/`, and the `inkboard-diagrams` skill, say that board paths are names, not file paths, on a bucket.

## Delivery order (each step is releasable)

1. Trait, `LocalFolder` and `Memory`; `folder.rs` and `serial` use the trait; no visible change; all existing tests green.
   - Done on the way (not in the order above): crate `inkboard-storage` with the trait, `LocalFolder`, `Memory`, a shared conformance suite; a `Mirror` (a local folder kept in step with a storage, one writer); an `S3` backend (hand-written SigV4, tested against a fake server and the AWS signature examples, **not yet against a real bucket**); `inkboard-server --mirror <folder or s3://...>`. This gives "no durable disk, one server" without touching `folder.rs`.
   - Still to do for this step: `folder.rs` and `inkboard-mcp` work with `Path`s (OS file locks, owner-only files, file identity for the agent, a link policy). Moving them onto the trait needs the trait to grow (locks, private files) or part of them to stay local. Steps 3 and 4 (several servers) need that.
2. `S3` backend plus fake server and conformance tests; `--storage` with a single server and the local journal; `ink storage check` and `copy`.
3. Optimistic concurrency and reload on conflict; polling of other servers' changes.
4. Home lease and redirects (several servers).
   - Done in a simpler form: **one lease for the whole server** (`leases/server`, same conditional-write mechanism), so several servers can be started on one copy, one works and the others wait, and a standby takes over (same identity, so the links keep working). Not done: servers working **at the same time on different boards**. Checked while building the first: a link names one server (address, identity), so per-board holders need links that follow the holder (a redirect or a front that routes by board); that is a decision of its own, to take with the people who use the links.
5. Assets stored apart (format bump).
6. Real R2 trial with a scoped token, load and fault tests.

## Open questions

- S3 client: hand-written SigV4 over the HTTP client the server already has (smallest binary and `cargo deny` list) or a crate (`rust-s3`; `aws-sdk-s3` is heavy). Recommendation: hand-written, the surface is six calls.
- Re-applying pending operations on a newer board (point 4): checked in `inkboard-core/src/history.rs`. Operations are addressed by page and object id and `Document::apply` ignores a missing page or object, so it is feasible. Limits: `Replace` writes the whole `after` object (two edits of the same object: the later wins, so the server must compare `before` with the remote object and report a conflict when they differ), and `Insert`/`Reorder` use positions (clamped, order may differ). Step 3 detects these cases and reports them instead of guessing.
- How long may a few seconds of delayed write cost an editor on a hard server crash (journal covers the same host only)?
- Costs on R2: no egress fee, but writes and listings are billed: delay and polling interval to tune with real numbers.
