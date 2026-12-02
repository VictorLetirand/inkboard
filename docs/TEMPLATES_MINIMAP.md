# Templates and the mini-map

*Version française : [fr/TEMPLATES_MINIMAP.md](fr/TEMPLATES_MINIMAP.md)*

## New from template

Main menu, *New from template*: a blank board, **Kanban**, **Retrospective**, **SWOT analysis**, **Flowchart** and a **three-tier architecture**. They are built by the application itself, in the language of the interface, from ordinary shapes, notes and arrows: no file, no image and no network is involved, and the result is a board like any other (undo starts from it). It asks the same question as *New board* when the current board has unsaved changes, and nothing changes before you answer. Not offered to a guest of a shared session.

## Mini-map

*View > Mini-map*, **off by default** (not saved with the board). A small card at the bottom right, above the *Share* card, shows the whole page with the part in view outlined. A click or a drag in it moves the view and does nothing else, whatever the tool. It is never in a presentation, a capture or an export, and it is not drawn in windows narrower than 640 points or when it would cover another card.

It stays cheap on a large board: at most 1 500 rectangles are drawn (the board is sampled), and the board is measured again only when it changes, at most four times a second. Measured in a debug build, 100 000 objects take about 5 ms to measure.