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
- A workspace's windows are in one group of tabs, or in two beside or below each other. The window that is used is the
  one the menus, keys and status bar are about.
- What belongs to the chosen thing (Properties, what will run) is in a panel at the end side. Full pages (Settings,
  Server Configuration) have their topics at the start side.

Everything that can take long or fail says so where it happens, and in the notifications (the bell).

## Keyboard

The keys are SSMS's; the [README](../README.md#shortcuts) lists them all and *Settings › Keyboard* shows them. A new command
gets SSMS's key, and in a browser a stand-in when the browser keeps that key for itself. On a Mac Cmd takes the place of
Ctrl. The menus there are in the menu bar of macOS; they show only keys with Cmd, because a key in that menu bar never
reaches the page.

Users can give every command of the menus keys of their own (Settings › Keyboard). Those go before the usual ones: a
command that lists keys in a menu needs an `id` there, and nothing else has to know about them.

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
- Keyboard-only operation, ARIA tree/grid/tab patterns, visible focus. axe looks at every page in the browser tests
  (`tests/e2e/specs/a11y.spec.ts`), with the contrast of each theme. A button's name for screen readers contains the
  words it shows. Two rules are left out: `region` (the bars that resize panes stand between the landmarks) and
  `target-size` (a check box is chosen with its whole line; with a finger, boxes are 24 px).
