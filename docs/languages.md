# Languages

SSMW speaks English and Central Kurdish (`ckb`, right to left). English is in the code; every other language is one
file, `apps/ui/www/locales/<tag>.json`, which the browser loads before it draws anything. Why it works this way:
[ADR-0009](adr/0009-languages.md).

Which language a page uses: the one chosen in SSMW (the button beside the theme, **View › Language**, or
**Settings**), else the first of the browser's languages that SSMW has, else English. The choice is kept with the
user's settings, so it follows them to another browser. Changing it loads the page again.

## Writing texts

Write the English text where it is shown, in one of these:

| | |
|---|---|
| `t!("Filter sessions")` | a text (`&'static str`) |
| `t!("Connect to {server}", server = name)` | with values (`String`) |
| `tn!(count, "{n} row", "{n} rows")` | about a number; the language picks its own plural form |
| `n!("File")`, shown with `tr(…)` | a text in a `const` or a `match` that is translated later |
| `known(&message)` | a message another crate made, like a problem found by `ssmw-domain` |

- **Whole sentences.** Never build one from pieces: word order differs. Values go in by name, so a translation can
  move them.
- Object names, SQL, file names and messages from SQL Server aren't translated. Neither is what SSMW writes into
  scripts and files: use `format!` there, not `t!` (from right to left, `t!` wraps values in invisible marks).
- The same English with two meanings needs two texts (`Runs` the count, `Runs:` before a statement).

Then run `cargo xtask locales`. It adds the new texts to each file as `""` (shown in English until translated) and
removes those that are gone. `cargo xtask check` fails when a file isn't up to date, when a translation lost a
placeholder, or when `view!` holds words that aren't marked.

## Translating

Fill in the `""`s. Keep every `{placeholder}`. For a text about a number, give one translation, or one for each
[plural category](https://www.unicode.org/cldr/charts/latest/supplemental/language_plural_rules.html) of the
language:

```json
"{n} rows": { "one": "…", "few": "…", "other": "…" }
```

## Adding a language

1. Add it to `LANGUAGES` in `apps/ui/src/language.rs`: its BCP 47 tag, its name in itself, whether it runs from
   right to left.
2. Create `apps/ui/www/locales/<tag>.json` with `{ "language": "German", "texts": {} }` and run
   `cargo xtask locales`: it fills in the texts to translate.
3. Translate, then look at every screen: long words show first in the rail, the toolbar and the tabs. The
   interface font covers Latin and Arabic scripts; another script needs its own in `apps/ui/www/fonts`.

## Right to left

The page is mirrored; SQL isn't. Code, paths, keys, execution plans and time lines run from left to right everywhere.

- CSS: logical properties (`margin-inline-start`, `inset-inline-end`), never `left` / `right`. Text that must stay at
  the page's side, whatever way it runs itself: `text-align: var(--start)` or `var(--end)`.
- Names and values that may run the other way than the page: `unicode-bidi: plaintext`.
- Arrow keys: ask `toward(key)`, which swaps Left and Right. Positions: `start_edge(rect, by)` or `rtl()`.
- Icons that point along the line are turned in `main.css` (look for `scale: -1 1`).
