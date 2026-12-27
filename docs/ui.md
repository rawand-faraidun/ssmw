# UI conventions

## Layout

Rail · menu bar · document tabs · pane · document · status bar.

- The **rail** holds the areas: Servers, Explorer, History, Scripts, Activity, and Settings at its end. Search
  is the box in the menu bar (F1).
- **Servers** is the first page: a card for each saved server with its version, its largest databases, whether
  it answers and which databases need a backup. The panel beside the cards opens the chosen server, or edits it.
- Every open server has its own workspace, as in MySQL Workbench: its Object Explorer and its document tabs (query
  windows, monitors, backups). Choosing a server that is open brings it to the front instead of connecting again;
  leaving it disconnects, after asking about open transactions.
- What belongs to the chosen thing (Properties, what will run) is in a panel at the end side. Full pages (Settings,
  Server Configuration) have their topics at the start side.

Everything that can take long or fail says so where it happens, and in the notifications (the bell).

## Keyboard (SSMS-compatible defaults)

| Action | Keys |
|---|---|
| Execute selection / all | F5, Ctrl+E, Cmd/Ctrl+Enter |
| Parse | Ctrl+F5 |
| Estimated / actual plan | Ctrl+L / Ctrl+M |
| Show / hide the results pane | Ctrl+R |
| Include Client Statistics | Shift+Alt+S |
| Open file / save / save as (desktop app) | Ctrl+O / Ctrl+S / Ctrl+Shift+S |
| Results to grid / text / file (SSMS: Ctrl+T for text, a browser shortcut) | Ctrl+D / Ctrl+Alt+T / Ctrl+Shift+F |
| New query (SSMS: Ctrl+N, a browser shortcut) | Ctrl+Alt+N |
| Comment / uncomment | Ctrl+K Ctrl+C / Ctrl+K Ctrl+U |
| Upper / lower case | Ctrl+Shift+U / Ctrl+Shift+L |
| Go to line | Ctrl+G |
| Bookmarks: toggle / next / previous / clear (SSMS's Ctrl+K Ctrl+N belongs to the browser) | Ctrl+K Ctrl+K / F2, Ctrl+K Ctrl+N / Shift+F2, Ctrl+K Ctrl+P / Ctrl+K Ctrl+L |
| List members (IntelliSense) | Ctrl+J, Ctrl+Space |
| Find / replace (one panel) | Ctrl+F |
| Refresh IntelliSense cache | Ctrl+Shift+R |
| `sp_help` on the selected name (every object when nothing is selected) | Alt+F1 |
| Cancel the running query | Alt+Pause |
| Object Explorer / Details / Properties | F8 / F7 / F4 |
| Change Connection: move the window's script to another open server | Ctrl+Alt+C |
| Find object by name in every database (SSMS: Ctrl+T, a browser shortcut) | Ctrl+Alt+F |
| Refresh the monitor / tree in front (never reloads the page) | F5 |
| Workspace 1…9 (Connections, then the servers) | Alt+1 … Alt+9 |
| Previous / next workspace | Ctrl+Alt+PageUp / Ctrl+Alt+PageDown |
| Move along tabs / close the focused tab | ←/→, Home/End / Delete |
| Results grid: change the cell in place / keep / cancel / next cell / NULL | F2 or double-click / Enter / Esc / Tab, Shift+Tab / Ctrl+0 |
| Command palette (servers, windows and the shell's actions by name) | F1, Ctrl/Cmd+Shift+P (Firefox keeps Ctrl+Shift+P: use F1) |

In the desktop app SSMS's own keys work, and the stand-ins above too:

| Action | Keys |
|---|---|
| New query | Ctrl+N |
| Results to text; without a query window in front: find object | Ctrl+T |
| Next / previous window | Ctrl+Tab / Ctrl+Shift+Tab |
| Close the window in front | Ctrl+F4 |
| `sp_who` / `sp_lock` | Ctrl+1 / Ctrl+2 |

On a Mac Cmd takes the place of Ctrl. Different there: Cmd+W closes the window in front, Cmd+. stops a query, Ctrl+M (not
Cmd) includes the actual plan, Cmd+, opens Settings. The menus are in the menu bar of macOS; they show only keys with Cmd,
because a key in that menu bar never reaches the page.

Browser-reserved shortcuts get documented alternatives. Browsers don't let a page take Ctrl+N, Ctrl+T, Ctrl+W,
Ctrl+Tab or Ctrl+1…9, so SSMS's Ctrl+1 (`sp_who`) / Ctrl+2 (`sp_lock`) query shortcuts and Ctrl+F4 / Ctrl+Tab window
keys aren't available: close a tab with its ✕ or Delete, switch windows with the tab strip or the command palette.

## Tokens & theming

Everything is in `apps/ui/styles/main.css`. Components use tokens, never their own colors:

- Surfaces `--desk` (behind everything), `--leaf` (where work happens), `--leaf2` (panes, heads); lines `--line`,
  `--line2`, `--line3`; text `--ink`, `--ink2`, `--ink3`; `--accent` with its shades; `--ok`, `--warn`, `--bad` with
  their soft backgrounds; `--prod`, `--staging`, `--test`, `--dev` for environments; `--code-*` for SQL.
- Each color is written once with `light-dark()`. The theme follows the system unless the user picks light, dark or
  high contrast (`data-theme` on `<html>`). The accent and the code colors are the user's choice too:
  an accent is one `--base` color, and its shades, the rail, the status bar and the dark bands (`--p1`…`--p5`) are
  mixed from it. High contrast keeps its yellow; the favicon stays the brand violet.
- Square corners, 1px lines, one accent. Fonts are IBM Plex Sans Arabic (Latin and Arabic scripts) and IBM Plex Mono,
  served by SSMW. Icons are masks: `icon("name")` with names from `apps/ui/styles/icons.css`.

**Sizes are in `rem`, and 1rem is 100 design pixels** (`0.13rem` = 13px). The user's scale (**View › Zoom**,
Ctrl+Alt+Plus / Minus / 0) is the root's font size, so everything follows it; 100% is 81% of the design size
(`Look::NORMAL_SIZE`), a compact app. Only hairlines (3px and
less) are in px. A length set from code is `settings::rem(design_px)`; code that
compares with measured pixels multiplies by `use_unit()`.

## Languages

Every text goes through `t!`, and the page must also work from right to left: [languages.md](languages.md).

## Rules

- Every dialog that changes a server offers **Script** (new tab / clipboard) and **Run**.
- Destructive actions on connections tagged *production* ask for confirmation.
- Keyboard-only operation, ARIA tree/grid/tab patterns, visible focus.
