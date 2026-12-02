# `ink check` and `ink diff`

*Version française : [fr/CLI_CHECK_DIFF.md](fr/CLI_CHECK_DIFF.md)*

Two read-only commands for scripts and reviews. Neither writes any file.

## `ink check board.inkboard [--json]`

Runs the layout check (overlaps, text that overflows, arrows through shapes, unbalanced pages...) on **every page**.

- Exit code **0**: no problem. **1**: at least one problem. **2**: the file could not be read (missing, damaged, too recent, not a board) with a one-line `error:` message.
- Text output: one block per page with problems; `--json`: `{ "ok", "pages": [{ "id", "name", "ok", "issues": [{ "kind", "severity", "message", "ids", "details" }] }] }`.

## `ink diff before.inkboard after.inkboard [--json]`

Compares two boards by page and object identifier: pages and objects added, removed and modified (text, position, style, bindings, group, lock, layer, link, page). The view of a page (zoom, scroll) and the order of the pages are not compared.

- Exit code **0**: identical. **1**: different. **2**: a file could not be read.
- Only native boards (.inkboard) can be compared: other formats get new random identifiers each time they are read. What check could not import is written on the error output as 
ote: .... Control characters in names and texts are shown as spaces.
- Everything stored is compared: besides text, position, style, bindings, group, lock, layer and link, a difference in arrowheads, route, label position, text formatting, code language, stroke kind or pressure, image colors or table header is an aspect content; layers and the stacking order of each page are compared too.
- Text output: a summary line (`pages: +1 -0 ~0; objects: +2 -1 ~3`) then one line per difference; texts are shown on one line, shortened. `--json` gives the same information with exact before/after texts.