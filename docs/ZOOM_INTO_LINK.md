# Zooming into a link

*Version française : [fr/ZOOM_INTO_LINK.md](fr/ZOOM_INTO_LINK.md)*

An option of the main menu, *View > Zoom into links*, **off by default**. A linked object shows the page it leads to inside itself, and zooming in goes into that page without the picture jumping.

- **Preview:** with the option on, a linked object that covers at least 25 % of the window and is at least 160 points wide shows its page inside itself: the page is fitted in the rectangle of the object (never stretched), clipped to it, and appears with a short fade (150 ms). It stays until the object covers less than 18 % (no flicker around the threshold). What the object itself shows stays under it, faded. The preview is painting only: it cannot be selected or edited, it is not in exports (PNG, SVG, PDF), the presentation or screenshots, and the document is never touched.
- **Depth:** two levels. The page that is shown, and what its own linked objects show; beyond that, a linked object is drawn as usual with its badge. A link to a page that is being drawn (A to B to A, or an object linked to its own page) is drawn as an ordinary object.
- **No preview** for a locked object, an object on a hidden layer or a locked layer, a link to a deleted page or to the page the object is on, or an object that is turned (no view can match a turned picture: it opens with the fade as before).
- **Hand-over:** zooming in with the pointer on an object that covers at least 60 % of the window makes the linked page the current page with a view computed so that every point of the screen stays where it was: no fade, no jump. Zooming out below 85 % of the zoom you arrived with goes back the same way. Several levels chain (A, then B, then C). *Back* still works.
- **Never** when the view moves by itself or you are doing something else: automatic fit, search jump, following a participant, presentation, a gesture in progress, text being edited; the previews are not drawn then either.
- **Trail:** once you have followed links, the card at the top right shows the way in ("Overview › Detail"); a click on a page of the trail goes back to it, *Back* goes back one step. A tab carries a small dot when an object leads to its page.
- **No flip-flop:** after a jump, nothing else opens or closes until you make a new zoom gesture (a pause of about a third of a second).
- The document is never modified: no undo step, and it works in read-only mode and in a shared session. The option is not saved with the board.
- Only objects that have a frame (shapes, notes, images) show a page, not arrows or strokes.
- **Cost:** the preview draws the linked page again, so a large page shown in several objects costs about as much as drawing those pages. With the option on and no preview shown, a board is not slower (measured on 100 000 objects).