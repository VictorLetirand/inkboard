# Zooming into a link

*Version française : [fr/ZOOM_INTO_LINK.md](fr/ZOOM_INTO_LINK.md)*

An option of the main menu, *View > Zoom into links*, **off by default**. It is the second step of page links: when you zoom in on a linked object, its page opens.

- **On:** zooming in (wheel or pinch) with the pointer on a linked object that covers most of the window (60 % of its area) opens the page it leads to, with a short fade. *Back* returns, and so does zooming out below 85 % of the zoom you arrived with.
- **Never** when the view moves by itself or you are doing something else: automatic fit, search jump, following a participant, presentation, a gesture in progress (mouse button down, drag), text being edited. A link to a deleted page or to the page you are on does nothing.
- **No flip-flop:** after a jump, nothing else opens or closes until you make a new zoom gesture (a pause of about a third of a second in the wheel or the pinch).
- The document is never modified: no undo step, and it works in read-only mode and in a shared session. The option is not saved with the board.
- Only objects that have a frame (shapes, notes, images) open a page, not arrows or strokes. The pause that re-arms is counted from the first frame drawn on the new page.
