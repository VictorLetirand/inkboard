# Changelog

All notable changes to Inkboard are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/) (pre-releases carry a hyphen, e.g. `0.2.0-beta.1`).

## [Unreleased]

### Removed

- The working notes (`context/`), the network and web trials (`spikes/`) and the original web prototype (`prototype-web/`). They stay in the
  history of the repository; `.tableau.json` boards still open.

## [0.2.0-rc.7] - 2026-12-21

**Release candidate.** Chinese, Japanese and Korean text in the desktop application, and `inkboard-server serve --mirror`, a copy of the served folder elsewhere (a folder, or a bucket compatible with S3) that lets a server run on a disk that is thrown away. **The copy to a bucket has been tried against a fake S3 server and a local MinIO, not yet against Cloudflare R2 or AWS S3.**

### Added

- **`inkboard-server serve --mirror <folder|s3://bucket/prefix>`**: the served folder is kept in step with a copy, boards, link keys and identity, so that the server starts again somewhere else with the same links. Several servers can share one copy (one works, the others wait and take over: `--mirror-lease-seconds`). See [docs/SERVER.md](docs/SERVER.md), "A copy elsewhere", and [docs/STORAGE_BACKENDS.md](docs/STORAGE_BACKENDS.md).
- The new crate `inkboard-storage`: where boards and their companion files live (a folder, memory, a bucket compatible with S3 behind the `s3` feature).

### Fixed

- **`serve --mirror`, a server cut off from the storage** went on serving for about a minute after another server had taken over: the right to
  work on the copy is now renewed on its own thread, a server that cannot renew it stops before it ends, and nothing is written to the copy
  once it is no longer sure of the right.
- **`serve --mirror`, an old served folder** started again after another server had worked on the copy kept serving the old boards and stopped
  copying them: a folder that did not change since its last pass now takes the newer file of the copy, a file the copy lost is put aside in
  `.mirror-aside/` (never deleted), and a file changed on both sides is still left alone and reported.
- **Chinese, Japanese and Korean text** was not drawn in the desktop application: the fonts of the system are now used for it ([#59](https://github.com/VictorLetirand/inkboard/issues/59)), and a line may end between two Chinese or Japanese characters, in the editor and in the final rendering alike. The web client and a machine without such fonts still cannot draw it.

## [0.2.0-rc.6] - 2026-12-02

**Release candidate.** A board server without a screen (with its web client and home page), links between pages with a deep zoom, an agent interface (MCP) that can draw, link and check, and, in the application, find in board, real frames, templates, web-address links and PDF import. **File format 4 and live-sharing protocol 8:** every app that hosts or joins a session must be updated, and a board that uses links, frames or web addresses is refused cleanly by older versions.

### Added

- **MCP `point_to_page`:** an agent can make an object lead to another page (or remove the link), and `describe_board` with detail "full" reports `link` ([details](docs/MCP.md)).
- **Page links:** a trail of the pages followed ("Overview › Detail") next to *Back*, a dot on the tab of a page that an object leads to, and `linked_from` in `manage_pages` (list) and `describe_board`; the notice of *Zoom into links* describes the deep zoom.
- **MCP `check_layout`:** reports page links that lead to a deleted page (`broken_link`) or round in a circle (`link_loop`).
- **Deep zoom (with *View > Zoom into links*):** a linked object that covers a quarter of the window shows the page it leads to inside itself (two levels deep, painting only: not selectable, not exported), and zooming in goes into that page, and out again, without the picture jumping or fading ([details](docs/ZOOM_INTO_LINK.md)).
- **Notices (F1):** put the pointer on a button or a menu entry and press F1 to read what it does and its shortcut; elsewhere, F1 lists every notice; on a touch screen, hold a finger still on a button for about a second. In English and French, offline, with a key that can be changed ([details](docs/HELP.md)).
- **Real frames:** a rectangle can be turned into a frame (context menu, or `add_frame`); moving it carries what is entirely inside it, locked objects excepted, as one undo step, with Ctrl to move it alone; duplicating, copying or cutting it takes its content (a cut leaves locked content in place) ([details](docs/FRAMES.md)). The optional field `is_frame` is part of file version 4 and of the sharing protocol.
- **Templates and mini-map:** *New from template* (blank, kanban, retrospective, SWOT, flowchart, three-tier architecture), built in code and translated, with the same confirmation as *New board*; an optional *Mini-map* (View menu, off by default) at the bottom right, sampled and cheap on large boards ([details](docs/TEMPLATES_MINIMAP.md)).
- **Links to a web address:** an object can open an `http`/`https` address (context menu, globe badge). Clicking always asks first, showing the whole address and the site (in punycode when its name is not Latin); nothing opens by itself and no request is made for a preview. Addresses are checked (no credentials, no control characters, bounded) in the editor, in files and in sessions; formats that cannot carry them say so on export ([details](docs/WEB_LINKS.md)). Part of file version 4.
- **Import a PDF to annotate (desktop):** *Import a PDF to annotate...* adds one page per PDF page, drawn by a thread of its own with a progress and a cancel, as a locked picture on a locked layer under your annotations, in one undo step. Limits on size, page count and dimensions; a damaged, truncated or encrypted file is refused with a reason; nothing in the file is run or followed. Uses the `hayro` renderer (MIT OR Apache-2.0); not in the web client ([details](docs/PDF_IMPORT.md)).
- **Remote agent for `inkboard-server` (`--mcp-http`):** an MCP client on another machine can draw on the boards of a served folder through `/mcp` of the home page (Streamable HTTP, JSON answers), with a bearer token of its own (`--mcp-token-file`, made by `inkboard-server mcp-token`; 32 characters or more, never the page's password) and optionally `--mcp-read-only`. It runs through the same execution as `--agent` (restore points, untrusted guest text, no file access: no `export`, `add_image` or `render` with `output`), names boards instead of paths, takes no cookie and refuses any request that carries an `Origin`, limits failed tries apart from the page and answers "busy" rather than queueing (a call whose connection ended is never run later; a valid token is accepted even while wrong ones are blocked; no server path in its errors; its `board_changes` look is its own, apart from `--agent`'s). **The token gives write access to every board of the folder** ([details](docs/SERVER.md#a-remote-agent---mcp-http)).
- **A board server without a screen:** `inkboard-server serve plan.inkboard` shares a board from a machine that has none, saves it as guests work, and keeps its links across restarts. Anyone who holds a link gets in with its rights. Built from the source or with Docker; see [docs/SERVER.md](docs/SERVER.md).
- **A whole folder of boards from one server:** `inkboard-server serve boards/` serves every `.inkboard` file of the folder with one network identity, each board keeping its own links, guests and file. Files added or removed are picked up while it runs, and a board gone for 5 minutes loses its links; `--max-boards` bounds them and `--new-links <name>` or `--new-links --all` renews links. Links made by serving a board alone are not taken over by a folder. The application and the web page need no change.
- **An agent on the board server:** with `inkboard-server serve ... --agent`, an MCP agent on the same machine draws on the served boards through `inkboard-mcp --live-file`; guests see it work. What it reads from a board is marked as untrusted, it cannot export or add image files, and the server keeps a restore point before its changes. `inkboard-server restore <board>` lists them and puts one back with the server stopped. See [docs/SERVER.md](docs/SERVER.md).
- **A home page for a served folder:** `inkboard-server serve boards/ --http --password-file password.txt` serves, behind one password of 12 characters or more, a page to list, create and import boards, show their links and make new ones; it cannot delete, rename, overwrite or download a board. It listens on this machine only, unless a proxy with HTTPS (`--public-url`) or `--plain-http`, with its warning, says otherwise. With `--web-dir` it also serves the web client of the same version at `/app/`, without the password; the Docker image holds that client. Without `--http` no port is opened.
- **Choose where an arrow attaches:** release an arrow end near the outline of a shape to fix it at that point of the outline, near a landmark (middle of a side, corner of a rectangle) to snap to it, or in the middle for the automatic attachment as before. Landmarks and the planned point are shown while dragging, and a fixed end is drawn solid. A fixed end follows the move, resize and rotation of its shape; no file format change ([details](docs/ARROW_ANCHORS.md)).
- **Shortcut notice:** when a shortcut file takes a default shortcut, the message no longer says a command has no shortcut when another one of its shortcuts stays active.
- **Export to Mermaid:** *Export…* > *Export as Mermaid (.mmd)* (and `ink convert board.inkboard diagram.mmd`) writes the current page as a `flowchart`: shapes and texts as nodes, arrows bound to shapes as links with their labels, heads and strokes, frames that hold shapes as `subgraph`s. The output is stable from one run to the next; texts are escaped with Mermaid's own codes so that the file imports again with the same nodes, links, labels and subgraphs. What a flowchart cannot hold (freehand strokes, images, tables, unlinked arrows) is counted and reported, never dropped silently ([details](docs/MERMAID_EXPORT.md)). The Mermaid import now also reads `#lt;`, `#gt;`, `#amp;` and numeric (`#35;`) codes.
- **`ink check` and `ink diff`:** `ink check board.inkboard [--json]` runs the layout check on every page (exit 0 none, 1 problems, 2 unreadable file); `ink diff before after [--json]` lists the pages and objects added, removed and modified by identifier (exit 0 identical, 1 different, 2 unreadable). Both are read-only ([details](docs/CLI_CHECK_DIFF.md)).
- **Zoom into a link (option, off by default):** *View > Zoom into links*. Zooming in on a linked object that covers most of the window opens its page with a short fade; *Back* or zooming out below the arrival level returns. Never triggered by automatic fit, search, following, presentation, a gesture in progress or text editing, and never modifies the document ([details](docs/ZOOM_INTO_LINK.md)).
- **Links between pages:** right-click an object, *Link to page…*, and a badge appears on it; a click opens that page and *Back* (a small button at the top right) returns, level by level. Following a link never modifies the board; setting and removing one is undoable, and refused on a locked object or in read-only mode. A deleted page leaves a broken link that undo repairs; copies keep the link; no badge in exports, screenshots or presentations. **File format version 4** is written only for a board that has at least one link (any other board is written as before, and an older build refuses a version 4 file rather than dropping the links). **Live sharing protocol v8**: a v7 guest still joins, read-only.
- **Restore points:** "Create restore point" in the main menu saves a full copy of the board (text being typed included), and "Restore points…" lists the copies of the current board with their age, kind (manual or automatic) and page count. An automatic point is made at most every ten minutes, and only if the board changed. The last 20 manual and 20 automatic points are kept per board. Opening a point never overwrites a file: it opens as a new unsaved board, and the board it replaces is kept first as an automatic point. Not available in the browser, nor while hosting or joining a shared session.
- **Find in board (Ctrl+F):** a small search bar looks for text in shapes, notes, texts, code blocks, table cells, arrow labels and formula sources on every page. Enter and Shift+Enter go to the next and previous result, the board jumps to its page and centers it, and Esc closes the bar. It never modifies the board. A shortcut file that already gives Ctrl+F to another command keeps that assignment; the search then has no shortcut until one is set in *Keyboard shortcuts*.

### Changed

- **Building from source needs Rust 1.100** (it was 1.91). The installers are not affected.
- **MCP, files of a server:** `inkboard-mcp` does not write a board served by `inkboard-server`, or anything in a served folder except a new board, and refuses to read or write names reserved for a server's files (`*.serve`, `*.links`, `*.lock`, `*.live.json`, `.inkboard-server*`).
- **Live sharing protocol v8:** update every app that hosts or joins a session. From this version on, a neighbouring version joins read-only instead of being refused, with a message telling the guest to update Inkboard (or reload the page) to edit.
- **File format version 3:** a board that uses shadow, SVG recoloring, arrowhead size, stroke arrows, connector attachment side, label position or vertical text alignment is now saved as version 3, so versions before 0.2.0 refuse it cleanly instead of silently dropping those settings. A board that uses none of them is saved exactly as before (version 2).
- **Empty board help:** an empty board now shows a discreet hint (pick a tool, double-click to type, and the shortcut to open a draw.io, Excalidraw or Mermaid file). It disappears with the first object and is never part of a screenshot or export.
- **Main menu:** *Clear the whole board* is now *Clear this page* (it only ever cleared the page shown), and *Export…* is drawn like the other entries (icon, same text column).
- **Main menu:** the export entries are grouped in one "Export…" sub-menu (PNG, SVG, PDF, draw.io, Excalidraw, JSON Canvas), so the menu fits a small window. Copying the image to the clipboard stays at the first level.
- **Small touches:** the font buttons show a word in their font (Sans, Hand, Serif, Mono) instead of "Aa"; "Join" is the highlighted button of the Join window, and both buttons are taller in a narrow window; unsaved changes are marked by an accent dot and normal-colored text in the title card.

### Fixed

- The main menu could stop opening for good after being scrolled and closed with Escape: it now opens at its top.
- A fitted view (templates, *Fit all*, opening a file) no longer slides under the floating cards; a long board name is shown; a new board is named in the language of the interface; on a dark board the text of a lightly filled shape stays readable; in a narrow window the page bar no longer sits on the other cards.
- **Live mode (MCP), shared boards:** an `add_image` written `inkboard_add_image` inside a `batch` is now refused like `add_image` while guests can edit.
- **Automatic backup:** a failed backup (full disk, unreadable folder) is now reported by a message, once, instead of being ignored silently.
- **Keyboard shortcuts window:** Escape closes it (it only ended the recording of a shortcut before). A click on a page tab shortens or empties the trail of the pages followed by links, and the trail sits under the list of the other participants in a shared session.
- **Board restored after a restart:** a board that was never saved and is restored from the safety copy now stays "Unsaved", so *New board* or a template asks before replacing it instead of silently deleting the copy.
- **Live mode (MCP):** the token that protects the local server now comes from the operating system's random source, and on Linux and macOS the file that holds it is readable by its owner only.

## [0.2.0-rc.5] - 2026-11-05

**Release candidate.** Two points of friction from daily use: the page bar adapts to the room available (ellipsized tabs, then a compact drop-down) and exports can cover several pages at once. No change to the file format or to live sharing.

### Added

- **Export dialog:** *Export as PNG / SVG / PDF / Excalidraw / JSON Canvas* now lets you tick the pages to export (All / None / Current page), export the selection only, and pick the PNG scale. Several pages give one file per page in a chosen folder (one download each on the web), PDF gives a single multi-page file.

### Changed

- **Page switcher:** the page bar no longer grows under the other cards. It measures the room left between the zoom and help cards, caps long tab names with an ellipsis (full name in a tooltip), then falls back to a compact `◀ name ▾ ▶ +` mode with a drop-down list of all pages (search field above 12 pages).

## [0.2.0-rc.4] - 2026-11-05

**Release candidate.** The MCP server learns to draw clean diagrams on its own: a `check_layout` tool that lists the layout defects with their ids, titled frames (`add_frame`), arrow attachment sides and label positions, grids and a richer `auto_layout`. Live sharing moves to protocol v6: update every app that hosts or joins a session.

### Added

- **MCP, unknown arguments:** a tool call (also inside `batch`) with an argument that is not in the tool's schema still runs and returns a `warnings` entry (`unknown argument "bold" ignored (did you mean ...?)`), once, in the dispatcher.
- **MCP, `check_layout`:** new warning `sparse_frame` (content under 30% of the frame, or an empty band over 200 units); `unbalanced` also reports `staircase` (top-level frames side by side with tops more than 60 units apart); new metrics `coverage` and `frame_top_offset`.
- **MCP, `create_board`:** `overwrite: true` replaces an existing file with a fresh empty board; without it an existing file is an error that says so.
- **MCP, `add_frame`:** `title_color` (default dark grey `#343a40`, kept on a re-fit).
- **MCP, `add_frame`:** new tool that draws a grouping frame around existing objects in one call: one `rect` with its own title (top left, bold), sized to the union of `ids` plus `padding` (default 40, room added for the title) and placed behind them, also correct inside another frame. Calling it again with `frame` re-fits the same frame after the content moved.
- **MCP, grid:** `arrange_objects` with `action: "grid"` (`columns`, `gap_x`, `gap_y`, `origin`, `cell` `max` / `fit`, `align` `center` / `start`) lays objects out row by row in the order given; an icon and its label count as one item.
- **MCP, `auto_layout`:** `gap_x` / `gap_y` set the spacing, `ids` limits the layout to some objects, an icon and its label (any group) are one node, and a frame is laid out as a cluster around its content like a Mermaid subgraph (the engine's `auto_layout_with`; the application's command gets the same group and frame handling).
- **MCP, connectors:** `add_connector` accepts `dash`, `font_size` (label) and `stroke_width`; the label is `label` or `text` in both `add_connector` and `update_object`.
- **MCP, icons:** `add_icon` takes `label_font_size`, `label_max_width` (long labels now wrap, default `max(2 × icon size, 140)`) and `label_side` (`bottom`, `top`, `right`, `left`). `search_icons` returns each icon's `aspect` and `wide` (wordmark logos), and retries an empty query with synonyms (`note`).
- **MCP, shapes:** `fit: "width"` (with `max_lines`) on `add_shape` and `update_object` computes the width that holds the text without splitting a word; both warn when the height had to grow or a word is wider than the text area.
- **MCP, `check_layout`:** new read-only tool that lists the measurable layout defects of a page with the ids involved: overlaps, text overflow and split words, text across a frame border, arrows through objects, crossing or merged arrows, arrow label collisions, duplicate or unattached arrows, text too small once exported (`export_width`), unbalanced layout; plus metrics (content box, aspect, smallest text in pixels, empty cells).
- **Arrow attachment side:** a connector end bound to an object can carry a side (`top`, `bottom`, `left`, `right`): it attaches at the middle of that side and the route leaves perpendicular to it (straight, elbow and curve). MCP: `from_side` / `to_side` on `add_connector` and `update_object` (`auto` clears). draw.io `exitX` / `exitY` / `entryX` / `entryY` and JSON Canvas `fromSide` / `toSide` map to it.
- **Arrow label position:** a connector label can sit anywhere along the path (`label_pos`, 0 to 1) and beside the line (`label_offset`); the canvas, the SVG / PDF / PNG export, the text editor and `check_layout` use it. MCP: `label_pos`, `label_offset` on `add_connector` and `update_object`. draw.io edge label geometry maps to it.
- **Title inside a shape:** a text can be aligned to the top or the bottom of its shape (`valign`), so a frame `rect` carries its own title (`align: left`, `valign: top`). MCP: `valign` on `add_shape` and `update_object` (and `align` on `add_shape`); draw.io `verticalAlign` and Excalidraw `verticalAlign` map to it, and a draw.io rectangle with its text at the top or bottom no longer gets a separate text object.
- **Live sharing protocol v6:** objects carry the new fields above, so every app of a session (host and guests) must be updated to this version. Boards that do not use the new fields are saved exactly as before, and older files open unchanged.

### Changed

- **Left/top-aligned text in a rect:** its text area starts 16 units (was 8) from the left border for left-aligned text and from the top border for top-aligned text, so a frame title clears the rounded corner (canvas, export, text fit and `check_layout` agree; `add_frame` and `auto_layout` leave the room needed).
- **Elbow arrows no longer share a line:** elbow connectors whose middle segments would run along the same line and overlap (one source fanning out to a column of targets, parallel links between two columns) are spread over parallel channels 10 units apart, on screen and in every export; `check_layout` no longer reports them as `shared_segment`, nor two arrows that only share their first segment when leaving the same point. Applies to arrows without waypoints, on pages of at most 150 elbow arrows.
- **Arrows on icons:** an arrow attached to an image (an icon) with no side now attaches at the middle of the side facing the other end instead of a point of its box that could be a corner.
- **MCP:** `move_objects` also moves the other members of the groups of the given ids (an icon and its label); `group: false` restores the previous behavior.
- **MCP:** `update_object` returns its warnings under `warnings` like every other tool (ignored parameters included, with the Markdown ones). `avertissements`, still returned with the ignored parameters only, is deprecated.

## [0.2.0-rc.3] - 2026-10-31

**Release candidate.** The first requests from outside users: an arrowhead at the end of a freehand stroke, a shape that opens its text when drawn, and named color swatches. Live sharing moves to protocol v5: update every app that hosts or joins a session.

### Added

- **Arrow at the end of a freehand stroke:** the style panel of the pen offers an arrowhead at the end (→ ▶ ● |), for the selected strokes and the next ones. Live sharing moves to protocol v5: update every app that hosts or joins a session.

### Changed

- **Shapes:** a shape opens its text right after it is drawn, ready to type (Escape or a click elsewhere leaves it empty).
- **Tooltips:** every color swatch and every arrowhead button now has a name in its tooltip (English and French); no more empty tooltip bubble.

## [0.2.0-rc.2] - 2026-10-30

**Release candidate.** Fixes the Linux AppImage, which stopped at startup on a system without `libxkbcommon-x11`; the macOS Apple Silicon installer is now built on `macos-15`.

### Fixed

- **Linux:** Inkboard no longer stops at startup on an X11 desktop without `libxkbcommon-x11` ("Library libxkbcommon-x11.so could not be loaded"): the AppImage now bundles it, and the .deb depends on `libxkbcommon-x11-0`.

## [0.2.0-rc.1] - 2026-10-30

**Release candidate.** Same code as 0.2.0-beta.4: the 0.2.0 features are complete and now being stabilized. Following versions are named
`rc.N` up to 0.2.0 (the AppImage catalog leaves out releases named `beta`).

## [0.2.0-beta.4] - 2026-10-29

**Pre-release.** Fixes for the 0.2.0-beta.3 features, and an AppImage that starts for every user.

### Fixed

- **Paste:** when the clipboard holds both text and a picture, the text wins: a single Excel cell now becomes a text box instead of a picture. A picture alone (a screenshot, an image copied from a browser) is still pasted as a picture. A trailing line break is no longer kept in a pasted text box.
- **Drop shadow:** turning the shadow on applies to the selection only; the next objects you draw no longer inherit it.
- **Drop shadow in the PDF export:** shadows are now drawn, as a soft vector shadow (the converter ignores SVG filters). In the PDF, the shadow of an image follows its rectangle rather than its transparency.
- **Arrowheads:** on a very short connector, heads are shortened (at most 40 % of the connector each) instead of overrunning its ends; other connectors are drawn as before.
- **Recolor an SVG:** the color popups close after a palette color is picked, and *All one color* starts from the image's first color instead of a fixed blue.
- **Browser end-to-end bench:** the three relay-blocked scenarios no longer fail with `puppeteer is not defined`.
- **AppImage:** the image is readable and runnable by every user (`AppRun` and folders were owner-only), so it starts under firejail and in the AppImage catalog test.

## [0.2.0-beta.3] - 2026-10-27

**Pre-release.** Four of the most requested whiteboard features, and live sharing moves to protocol v4: update every app that hosts or joins a session.

### Added

- **Paste from a spreadsheet:** a range copied from Excel, LibreOffice or Google Sheets (tab-separated text, quoted cells included) becomes a table, sized to its content, in one undo step. Up to 200 rows × 50 columns (a message says when the paste was cut). Tab-indented text such as code is still pasted as text.
- **Recolor an SVG image:** the style panel shows one swatch per color found in an imported SVG (multicolor logos included); each one can be replaced, all can be set to one color, and *Original colors* undoes it. The SVG / PNG / PDF, draw.io and Excalidraw exports use the new colors. MCP: `update_object` takes `recolor`.
- **Arrowhead size:** S / M / L / XL in the style panel, for every kind of head; draw.io `startSize` / `endSize`. MCP: `head_scale` on `add_connector` and `update_object`.
- **Drop shadow** on shapes, images, tables and connectors: a button in the style panel, in the SVG / PNG exports and draw.io (`shadow=1`). MCP: `shadow`. Not yet in the PDF export, whose converter ignores SVG filters.

### Changed

- **Live sharing: protocol v4.** Objects carry the new fields above, which an older version would drop when it edits them, so an older app and this one no longer join each other: the guest is told to update. The web page speaks v4 once it is published, so a host on 0.2.0-beta.2 or older must update for browser guests to join.

## [0.2.0-beta.2] - 2026-10-26

**Pre-release.** Follow-up of 0.2.0-beta.1, mostly for what an AI agent draws through the MCP server and for the Mermaid import, after a first
use on a documentation set of about 400 diagrams. The known limitations of 0.2.0-beta.1 below still apply.

### Fixed

- **Mermaid import:** a link no longer runs straight through a node it does not link (it used to happen to links between subgraphs and to long links in dense diagrams): its waypoints now go around the nodes in its way. Class and entity-relationship diagrams too.
- **Mermaid import:** the content of each subgraph is laid out on its own and placed as one block, so the frames of subgraphs no longer overlap (nested ones stay inside their parent), and the `direction` written in a subgraph is honoured when no link joins it to the outside (state diagrams: composite states too).
- **Mermaid import:** a link written to a subgraph (`B --> Back`) no longer creates a stray box named like the subgraph: it is attached to the subgraph's frame. A `;` inside a quoted label (`A["a; b"]`) no longer cuts the node in two.
- **MCP server:** a page given as text (`"2"`) selects that page number; `batch` accepts the `inkboard_` prefix that some clients add to tool names.

### Added

- **UML and entity-relationship arrowheads:** diamond (filled and hollow), hollow triangle and the crow's foot family (many, one or many, zero or many, exactly one, zero or one), in the arrowhead buttons of the style panel, in the MCP tools (`head_start`, `head_end`), in the SVG / PNG / PDF exports, in draw.io (`diamond`, `ER…`, `endFill`) and Excalidraw (`diamond`, `crowfoot_…`). They are stored in separate optional fields of the connector, next to the original heads, which keep the closest one: an older version ignores the new fields and draws that head, and a board that does not use them is written exactly as before. Class and entity-relationship diagrams imported from Mermaid now use them (the «composition» / «aggregation» names on the links are gone).
- **Mermaid import:** `classDiagram` and `erDiagram`. A class or an entity becomes a table (name, attributes, methods; or type, name, keys and comment) and links become bound connectors: inheritance and realization end in a hollow triangle, composition and aggregation in a diamond, and an entity link ends in crow's foot symbols and spells out its cardinalities. `direction` is honoured.
- **MCP server in a container:** a `Dockerfile` (`packaging/docker/mcp.Dockerfile`) builds `inkboard-mcp` in file mode (`--no-live`, confined to a mounted folder), for MCP clients and directories that start servers through Docker. A `glama.json` declares the maintainer of the listing on Glama.
- **MCP `export`:** creates the missing folders of `output` (under the allowed root, as `render` does), and a `.png` can be given a `width` in pixels or a `scale`, so that diagrams come out at the same width.

### Changed

- **Automatic layout** (Mermaid import, MCP `import_mermaid`, the *Auto layout* command): large and cyclic graphs are drawn much more compactly. Cycles are broken by reversing fewer edges, a node that only points far down is no longer left on the first rank, the crossing reduction tries three starting orders and swaps neighbours, and the lines of long edges run closer together. On a random graph of 40 modules with cycles, the drawing is about half as high with about half the edge length; on layered dependency graphs, crossings drop by 45 to 50 %. Only the positions computed by the layout change: files and the sharing protocol are untouched, and boards already saved keep their positions until the layout is run again.

## [0.2.0-beta.1] - 2026-10-25

**Pre-release.** The headline feature, live sharing, is new: it is covered by automated tests (including simulated crowds and hostile inputs) and
has been tried by hand on a few devices and networks, but not widely. See the known limitations below.

### Added

- **Live sharing (beta).** Click *Share* to get a link; people who open it edit the same board in real time.
  - Your computer hosts the session: no server to install. You approve each person, with an *edit* link or a *read-only* link.
  - Guests join from the application or from **a web page with nothing to install** ([victorletirand.github.io/inkboard](https://victorletirand.github.io/inkboard/);
    *Copy web link* in the Share window). Chrome, Edge and Firefox are tested.
  - Names and live cursors for the host, every guest and the AI agent; each guest undoes only their own edits; images are shared.
  - End-to-end encrypted; connections are direct when possible and go through a relay otherwise (a public one by default; you can
    [run your own](docs/RELAY.md)); short network cuts are survived and the session reconnects on its own.
  - On networks that block the relay (some company gateways), the application says so and offers *Copy the diagnostic*.
  - Designed for 20 participants (default cap 10), load-tested with up to 100 simulated guests. See [docs/SHARING.md](docs/SHARING.md) and [docs/WEB.md](docs/WEB.md).
- **Web build** of the application (guest page), built and deployed by CI to GitHub Pages.
- **Built-in fonts** (Noto Sans, Gelasio, Patrick Hand, Hack) so that text lays out identically on every platform and in the browser; setting *Use built-in fonts*.
- **MCP server v2:** 27 tools (icons, rendering to an image, edit / find / arrange, rich text, atomic `batch`); the agent's cursor is shown to every participant.
- Load-testing tool `inkboard-crowd` and a browser end-to-end bench (`crates/inkboard-app/web/test/`).

### Changed

- **Windows installer:** built with [Installway](https://github.com/tooltip-focus/installway) (per-user `.exe`, no administrator rights) instead of WiX/NSIS; the `.msi` is gone (thanks @gaetandezeiraud, #4).
- Code cleanup and `clippy::pedantic` enforced across the workspace (thanks @gaetandezeiraud, #5).
- Minimum supported Rust version is now 1.91.
- The licensing section of the READMEs explains the dual MIT / Apache-2.0 license (#7).

### Known limitations

- **Company networks:** the public relay is blocked behind some TLS-inspecting gateways. The error message was reworked and tested in simulation only; it has
  not been confirmed behind a real gateway.
- **Safari and iOS are not tested** (WebKit was exercised through an approximation only). The web page can join a session but cannot host one.
- **Windows:** the installer is not code-signed (SmartScreen shows "Windows protected your PC"), and it registers the `.inkboard` file type only: a shared
  `inkboard://` link must be pasted into *File → Join a session…* (or use the web link). Linux and macOS packages register the scheme.
- 100 guests work but are not a normal use (multi-second latency peaks); very large boards (20,000 objects and more) take a few seconds to reach a new guest.
- Open security findings: a heavy SVG filter sent by a hostile host, a public DNS name resolving to a
  private address, and a single frame over 1 MiB from the host (recovered by a snapshot).
- Linux and macOS builds pass CI but have not been used by hand yet.

[Unreleased]: https://github.com/VictorLetirand/inkboard/compare/v0.2.0-rc.7...HEAD
[0.2.0-rc.7]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.7
[0.2.0-rc.6]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.6
[0.2.0-rc.5]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.5
[0.2.0-rc.4]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.4
[0.2.0-rc.3]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.3
[0.2.0-rc.2]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.2
[0.2.0-rc.1]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-rc.1
[0.2.0-beta.4]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-beta.4
[0.2.0-beta.3]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-beta.3
[0.2.0-beta.2]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-beta.2
[0.2.0-beta.1]: https://github.com/VictorLetirand/inkboard/releases/tag/v0.2.0-beta.1
