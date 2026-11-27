# Links between pages

*Version française : [fr/PAGE_LINKS.md](fr/PAGE_LINKS.md)*

An object (shape, note, text, table, image...) can **point to another page**: a small badge appears on it, a click opens that page, and **Back** returns. Use it for a table of contents, or to keep the detail of a block on its own page.

## Using links

- **Set a link:** right-click the object, *Link to page…*, then pick one of the **other** pages of the board (the current link, if any, is highlighted). It is one undo step.
- **Remove it:** right-click the object, *Remove link* (undoable too).
- **Follow it:** click the small arrow badge just outside the top right corner of the object (so it never hides the object or its resize handle). The badge keeps the same size at any zoom and is not shown for an object that is only a few pixels wide on the screen: zoom in to see it. Clicking it never moves or selects the object. A page that was never shown is fitted to the window.
- **Go back:** *Back*, a small button at the top right under the other cards (under the search bar when it is open), returns to the page you came from. Links can be chained: *Back* goes up one level at a time, and skips a page that was deleted in the meantime.
- Following a link only changes the page you look at: it adds nothing to undo, it does not modify the board, and it works for a read-only guest. It validates the text you were typing first, and stops following another participant's view.

## Rules

- A link cannot be set or removed on a **locked** object, nor by a read-only guest (a message says so).
- **Copy, paste and duplicate** keep the link.
- If the linked page is **deleted**, the link becomes *broken*: the badge is gray, its tooltip says the page was deleted, and clicking it does nothing. The link is kept, so undoing the page deletion repairs it.
- Objects on a hidden layer show no badge.
- A link that points to the page the object is on (for example after pasting the object on its target page) has a gray, inactive badge.
- *Back* is forgotten when the board is replaced (a new board, another file opened, a restore point opened).
- Badges are an editing aid: they are **not** drawn in exports (PNG, SVG, PDF...), screenshots or the presentation, and links are **not followed during a presentation**.

## Files and sharing

- **Other formats lose the links:** the draw.io, Excalidraw and JSON Canvas exports (and PNG, SVG, PDF) do not contain them, and importing those formats gives no link. Only the Inkboard file keeps them.
- A board is written as file **version 4** only if at least one object has a link; any other board is written exactly as before (version 2 or 3). An older Inkboard refuses a version 4 file with a message asking to update, rather than silently dropping the links.
- Live sharing moves to protocol **v8**. A guest still on v7 joins read-only, as for any neighbouring version (see [SHARING.md](SHARING.md)), and updating Inkboard lets it edit and follow links again.