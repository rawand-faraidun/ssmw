# Tables, diagrams and moving data

## Table designer

**New Table…** on *Tables* and **Design** on a table open the designer: the columns as a grid, and below it everything
about the chosen one. A type is typed as in T-SQL (`nvarchar(40)`, `decimal(10, 2)`, an alias type by its name) or picked;
typing in the last row adds a column, the arrows move a new one. **Primary key**, **Unique**, **Identity**, a default, a
formula, a collation and a description are set there too.

- **Indexes**, **Keys** and **Constraints** have a list each and a form for the chosen one: key and included columns in
  order, filter, fill factor and compression; foreign keys with what happens on delete and update, whether they are
  enforced and whether the rows already there are checked; checks. A name left empty gets a usual one
  (`PK_Customer`, `FK_Order_Customer`). **Triggers** lists the triggers with a script for a new one, and
  **Permissions** opens the table's own page.
- Taking out a column shows what goes with it (its default, keys, indexes and checks). A new name for a column is a
  rename, and follows into the table's own keys, indexes, checks and formulas; code elsewhere keeps the old name, which
  the question before **Apply** says.
- The bar at the bottom counts what isn't saved. **See the script** opens the `ALTER TABLE` script instead of running it;
  **Apply** runs it in a query window, as one transaction: it all works or nothing changed. What depends on a
  changed column (keys, indexes, checks, foreign keys of other tables) is dropped and made again around the change.
- What SQL Server can't change in place, such as turning identity on for a column that is there, is said and not
  worked around: SSMW never makes a second table and copies the rows behind your back. Columns that are generated,
  encrypted or part of a period are shown and left alone.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/design-dark.webp">
  <img src="../images/design-light.webp" alt="The table designer">
</picture>

## Database diagrams

**Database Diagram** on a database draws its tables and the foreign keys between them. A line starts at the column that
points and ends at the one it points at: a crow's foot where many rows can be, a bar where there is one, a circle when the
column may be NULL; a dashed line is a key that is turned off.

- With more than 60 tables, those with the most keys show first. The list on the left ticks others, **Add its neighbours**
  those beside the chosen table. **Columns** shows all, only those in keys, or none.
- Drag a table, or use the arrow keys (with Shift one pixel at a time). Drag the sheet to move around, Ctrl+wheel zooms, **Fit** shows
  everything, **Arrange** finds new places. Enter or a double-click opens the table's designer; Delete takes the table off the
  diagram, never out of the database.
- **SVG** and **PNG** save the picture. Which tables show, and where, is remembered for each server and database in this
  browser (or by the app). Diagrams made in SSMS aren't read.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/diagram-dark.webp">
  <img src="../images/diagram-light.webp" alt="A diagram of tables and their foreign keys">
</picture>

## Generate Scripts

**Generate Scripts…** on a database writes a script that makes it again: all of it, or the objects ticked in the list
(by kind, by name, one by one).

- **Structure**, **Structure and rows** or only **Rows**. Indexes, foreign keys, permissions, descriptions, and
  filegroups with partitions can be left out; without the last one, everything goes to the default filegroup of the new
  database.
- **Only what isn't there yet** leaves existing objects alone (and tables that have rows); **Drop everything first**
  drops the ticked objects, with their rows, before it makes them. To script into a database of another name, turn off
  **Begin with USE** and run the script there.
- The script goes into a query window, one `.sql` file, or a `.zip` with a file for each object, for source control.
  The page can be used again right away, and **Cancel** stops a long one.
- Everything comes in an order that runs: users, roles and schemas, types, tables, functions, views and procedures by
  what needs what, then the rows, foreign keys, triggers, role members and permissions. Rows are `INSERT` statements of up to
  1,000 rows; computed, generated and `rowversion` columns are SQL Server's own to fill.
- What can't be scripted is named at the end of the script and on the page, with the reason: encrypted modules, CLR
  modules, rows of columns that are always encrypted. Logins, jobs, row-level security policies, full-text
  indexes and the database's own options aren't part of the script.

## Import Data

**Import Data…** on a database puts the rows of a file into a new table, or into one that is there; on a table, into that
one. The file is read in the page itself, never kept by SSMW.

- **Files**: CSV and other text with separators (of any size), JSON (a list of objects, or an object on each line) and
  Excel workbooks (`.xlsx`), these two up to 200 MB.
- SSMW finds the encoding, the separator and whether the first row has the names; what it got wrong can be changed. The
  first rows show, and the types of a new table's columns come from *all* values of the file: `0123` stays text, a column
  with `1.5` in the last row is a `decimal`.
- **Existing table**: each column gets the column of the file with the same name (`Customer Id` fits `customer_id`), or
  the one you choose. Values for an `IDENTITY` column are kept. **Delete the rows that are there first** replaces them.
- **Dates and decimals**: a file says `1/2/2026` and doesn't say which number is the day. SSMW looks at the whole column, and
  tells you when it can't know. Then choose it under *Values*.
- **All or nothing**: the rows go into a temporary table first, where SQL Server converts them; then one transaction moves
  them all. Rows that SQL Server refuses are listed with their line and the reason, and can be saved as CSV. *Rows that may
  be left out* says how many of them are acceptable; with one more, nothing is imported.

The account needs the permission to insert into the table (and to create one). Triggers and constraints work as for any
other insert.

## Export Data

**Export Data…** on a table or a view saves all of its rows as CSV, an Excel workbook, JSON or (tables) an `INSERT` script,
without showing them first. Choose the columns to take. An Excel sheet holds 1,048,576 rows: more go on with the next sheet.

## Compare

**Compare…** on a database puts it beside another one, on the same server or on any other server that is open. The first is
the *source*, the second the *target* (**Swap** turns them round). The page only reads: it writes a script that makes the
target like the source and opens it in a query window on the target, where you read it and run it.

**Structure** lists the objects that differ, that only the source has and that only the target has; choose a name to see the
two definitions side by side. Spaces and comments in code, collations, filegroups and partitions, and the order of columns
don't count as differences unless you say so, and names SQL Server made up for keys and constraints never do. Tick what
goes into the script:

- Tables are changed where they are, with their rows; they are never made again. The script starts with what would be lost.
- What only the target has isn't ticked by itself: the script would drop it. New users aren't either, as they need a login.
- What can't be changed in place (a type, a partition function, the order of columns) is listed under *Left out*.
- The statements run one after the other, not in one transaction. Compare again afterwards to see that nothing is left.

**Rows** compares the tables both databases have, row by row. The two tables need the same primary key, or a unique index
on the same columns that can't be `NULL`; computed and `rowversion` columns, columns only one of them has and identity
columns outside the key are passed over. The list counts the rows that differ, and **Rows** shows the first 100 of them with
both values. The script inserts, updates and, if you tick it, deletes; it runs in one transaction. Triggers on the target
fire. A table with more than 1,000,000 rows isn't compared, and a script too long for a query window is saved as a file.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/compare-dark.webp">
  <img src="../images/compare-light.webp" alt="Two databases compared">
</picture>
