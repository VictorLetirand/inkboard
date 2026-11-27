# Export to Mermaid

*Version française : [fr/MERMAID_EXPORT.md](fr/MERMAID_EXPORT.md)*

A page can be written as a Mermaid `flowchart`, to put a diagram in a README, a wiki or a pull request.

- **In the application:** main menu, *Export…*, *Export as Mermaid (.mmd)*. The current page is exported.
- **On the command line:** `ink convert board.inkboard diagram.mmd` (the first page; `--page N` for another one).

## What is written

- Every **shape and text** becomes a node, with its text as the label. Ellipses are circles, diamonds are decisions, rounded rectangles are rounded, other shapes are rectangles. Triangles have no Mermaid equivalent: they are written as rectangles, and counted.
- Every **arrow bound to a shape at both ends** becomes a link, with its label, its heads (`-->`, `---`, `<-->`) and its stroke (dashed `-.->`, thick `==>`). An arrow bound to a frame links the subgraph.
- A **frame** (an empty rectangle that holds other shapes) becomes a `subgraph`; the text at its top is the title; frames inside frames nest.
- The direction is left to right when the diagram is clearly wider than tall, top to bottom otherwise.

The output depends only on the page: exporting the same page twice gives the same text. Texts are escaped with Mermaid's own codes (`#quot;`, `#35;`, `#lt;`...), so quotes, brackets, `;`, `|`, `<`, line breaks and words like `end` cannot break the diagram, and the file can be imported again (*Import Mermaid…*) with the same nodes, links, labels and subgraphs.

## What is not written

A flowchart cannot hold **freehand strokes, images, tables, arrows that are not bound to a shape at both ends**, or objects on **hidden layers**. They are never dropped silently: the application shows how many were left out, and `ink` prints a note.

The layout is not exported: Mermaid lays the diagram out itself, so positions, sizes and colors of the board are not kept.