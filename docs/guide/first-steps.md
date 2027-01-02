# First steps

1. **New server** on the first page. Type its address (`sql1.example.com`, `10.0.0.5,1433`, `localhost`), the login and its
   password, and press **Test**. A server that made its own certificate, as a new one does, isn't trusted at once: SSMW says
   so and asks. Then **Add and connect**.
2. The server opens with **Object Explorer** at the side and a **query window**. Choose the database above the script,
   write, and press **F5**.
3. Right-click things: a table has *Select Top 1000 Rows*, *Design* and *Script as*, a database *Back Up…*, *Reports* and
   *Properties*, a folder *New…*.
4. **F1** finds everything else: objects, pages, commands and settings, by a part of their name.

If you know SSMS: **F5**, **Ctrl+E**, **Ctrl+L**, **Ctrl+M**, **F7**, **F8** and **Ctrl+K Ctrl+C** do what they did.
In a browser *New Query* is **Ctrl+Alt+N**, because Ctrl+N belongs to the browser. [All keys](shortcuts.md).

## Finding your way

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/query-dark.webp">
  <img src="../images/query-light.webp" alt="A query window: Object Explorer on the left, the script, its results below">
</picture>

- The **rail** at the side goes to your **Servers**, shows or hides Object **Explorer**, and opens query **History**,
  saved **Scripts**, **Activity** (what runs on the server in front) and **Settings**.
- The **menu bar** has everything else, with its keys. **F10** goes to it; so does Alt with a menu's first English
  letter (Alt+F for File).
- **Search** (the box in the menu bar, **F1** or **Ctrl+Shift+P**) finds objects, commands, servers, open windows and
  settings by part of their name. Every word must match; pick with ↑/↓ and press Enter.
- The **bell** keeps what finished or failed while you looked elsewhere.

**Settings** holds the language, the theme, the accent and code colors, the text size and the row height, with a
preview beside them. They are kept with your account and follow you to another browser. Two are also in the menus:

- **View › Language**: English or Central Kurdish (کوردی), which turns the page from right to left. The page starts
  again in the new language, so it asks first while servers are open.
- **View › Zoom**: the size of everything, 70% to 200%; 100% is compact (Ctrl+Alt+Plus, Ctrl+Alt+Minus, Ctrl+Alt+0 for normal).

### Panes, tabs and two windows at once

- **Object Explorer** (F8) and **Properties** (F4) can be hidden and shown again, from the **View** menu too.
- Drag the line between a pane and the documents to resize it (or focus it and use ← / →).
- Query windows, monitors and dialogs open as tabs in the middle. Drag a tab to another place, or right-click it to
  rename it, **pin** it (it stays first, and *Close all* leaves it), **duplicate** a query window, or close several.
- **Two windows at once**: **Move to the side** or **Move below** in the tab's menu, or drag the tab onto that part of
  the page. Each side has its own tabs, and new windows open on the side you use. Drag the line between them to resize;
  **Move back** or closing its last tab ends the second side.
- **View › Results beside the script** puts the results of query windows next to the script instead of below it. Drag
  the line between them to share the room.
- **Theme** (top right) picks light, dark or high contrast, or follows your system.
- **Without a mouse or a screen:** everything can be reached with the keyboard, and the
  tree, the tabs, the results and every field tell a screen reader what they are.
- **Your settings follow you:** the theme, the language, the panes and their widths, your default query options and your
  own keys, queries and toolbar are kept by SSMW with your account, so another browser opens the same way. They are
  saved a moment after each change.

### When the connection to SSMW drops

The status bar says *Disconnected · retrying…* and the page reconnects on its own. Your server tabs and query
windows stay: for five minutes (`SSMW_SESSION_GRACE`) SSMW keeps their SQL Server connections, so temp tables and
open transactions are still there when the page is back. A script that was running keeps running; what it returned
while the page was away isn't shown — the window says so, follows it until it ends, and **Cancel** stops it. After
the five minutes the connections are closed (open transactions roll back) and the windows say so.

Closing or reloading the page closes its SQL Server connections at once. Scripts in open windows are kept in the
browser and offered again.
