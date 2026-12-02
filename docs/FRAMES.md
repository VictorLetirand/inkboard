# Frames

*Version française : [fr/FRAMES.md](fr/FRAMES.md)*

A **frame** is a rectangle that carries what is inside it. Any rectangle can become one: right-click it, *Turn into a frame* (and *Release the frame* to make it a plain rectangle again). The MCP tool `add_frame` makes frames too. On screen, a small dashed square above its top left corner tells a frame from an ordinary rectangle; it is never exported. Existing rectangles do not change.

- **Moving a frame** (with the mouse or the arrow keys) carries every object that is **entirely inside it when the move starts**, nested frames and their content included, except locked objects (and objects on a hidden layer). Arrows bound to a moved shape follow it; an arrow with both ends inside is carried; one that leaves the frame is not, and stays attached to what it is bound to.
- **Hold Ctrl** (Command on macOS) when the gesture starts, or while pressing the arrow keys, and the frame moves alone.
- **Resizing or deleting** a frame never touches its content.
- **One undo step** per gesture, however many objects moved. In a shared session each participant's move carries the content the same way.
- **Duplicating, copying (Ctrl+C, Ctrl+V) or dragging with Alt** a frame takes its content with it, locked objects included. *Cut* takes the frame and its content off the board in one undo step; locked content stays where it is and is not put in the clipboard.
- The mark is the optional field `is_frame` of a rectangle, in file version 4 and in the sharing protocol (rejected on any other shape). Other formats (draw.io, Excalidraw, JSON Canvas) draw the frame as a plain rectangle.