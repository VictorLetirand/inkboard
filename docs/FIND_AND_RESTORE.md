# Find in the board and restore points

*Version française : [fr/FIND_AND_RESTORE.md](fr/FIND_AND_RESTORE.md)*

## Find (Ctrl+F)

**Ctrl+F** (or *Find in board* in the main menu, under *Select all*) opens a small search bar at the top right. Type a text: the board jumps to the first result.

- **What is searched:** the text of shapes, sticky notes, texts and code blocks, table cells, arrow labels and the LaTeX source of formulas, on **every page**. An object counts once, however many times the text appears in it.
- **How:** upper and lower case do not matter, accents do (`ete` does not find `été`), and a part of a word is enough. Objects on hidden layers are skipped; locked objects are found.
- **Moving between results:** **Enter** goes to the next one, **Shift+Enter** to the previous one (it wraps around), the arrow buttons do the same, **Esc** or the cross closes the bar. The counter shows `2 / 7`; "No results" is shown when nothing matches.
- **A jump** changes page when needed, selects the object (the whole group if it is grouped) and centers it without zooming in further.
- Searching never modifies the board (nothing is added to undo). It is not available during a presentation. If your shortcut file already gives Ctrl+F to another command, that assignment is kept, you are told once at startup, and the search has no shortcut until you set one in *Keyboard shortcuts* (the menu entry always works).

## Restore points

A restore point is a **full copy of the board** (the text you are typing included) that you can come back to later.

- **Create one:** main menu, *Create restore point*. *Restore points…* lists the points of the current board with its name, the age ("5 min ago"), whether it is manual or automatic, and the number of pages.
- **Automatic points:** at most one every 10 minutes, and only if the board changed since the last point. One is also made just before a point is opened.
- **How many:** the last 20 manual and the last 20 automatic points are kept for each board; older ones are deleted. Only the files Inkboard wrote there are ever deleted.
- **Opening a point never overwrites a file.** Its content opens as a **new unsaved board** (*Save* asks where to keep it). The board you were on is kept first as an automatic point; if that fails, nothing is opened. A point that cannot be read is shown as such in the list; the others stay usable.
- **Where they are:** in the `restore` folder of Inkboard's data folder, one sub-folder per board (whose name is derived from the board's file path, so a board that is moved or renamed starts a new history; boards never saved share the folder `untitled`):

  | System | Data folder |
  |---|---|
  | Windows | `%APPDATA%\Inkboard` |
  | macOS | `~/Library/Application Support/Inkboard` |
  | Linux | `$XDG_DATA_HOME/Inkboard`, or `~/.local/share/Inkboard` |

  Images no longer used by the board are left out of the copy.
- **Not available:** in the browser version, while you are a guest of a shared session (the board is someone else's and no copy of it is kept), and while you are hosting one. The entries of the menu are then grayed out.
- Restore points are a safety net on **your computer**; they are not a backup (they live next to the autosave in the same folder).