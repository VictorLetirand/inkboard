# Choosing where an arrow attaches

*Version française : [fr/ARROW_ANCHORS.md](fr/ARROW_ANCHORS.md)*

When you draw an arrow or move one of its ends onto a shape, where you let go decides how it attaches:

- **Near the outline** of the shape (within about 10 points on the screen, inside or outside): the end is **fixed at that point of the outline**. This works on the real outline of a rectangle, ellipse, diamond or triangle.
- **Near a landmark** (within about 14 points): the end **snaps to the landmark**. The landmarks are the middle of the four sides and, for a rectangle, its four corners; for a diamond or a triangle, its vertices (and the middle of the triangle's base).
- **In the middle of the shape**: the end stays **automatic**, as before: the arrow leaves from the side that faces the other end and follows when you move things.

The distances are measured on the screen, so they do not depend on the zoom. On a small shape they shrink so that its middle can still be reached.

While you drag an end over a shape, its landmarks are shown as small dots and the point where the end would be fixed is marked with a ring. On a selected arrow, an end fixed at a chosen place is drawn **solid**, an automatic one is **hollow**.

A fixed end is stored as a position in the shape's box, so it **follows the shape** when you move, resize or rotate it. Moving an end is one undo step. Shift and snapping to the grid change nothing for an end released on a shape. If an agent had set a *side* on that end, fixing it removes the side (the side would otherwise win).

Files keep the fixed ends (the file format already had them). draw.io files carry them as `exitX`/`exitY` and `entryX`/`entryY`, written with two decimals, so a point read back from draw.io can differ by up to half a hundredth of the shape's size. Copy and paste keep them.