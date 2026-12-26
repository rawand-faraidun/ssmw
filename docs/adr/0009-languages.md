# ADR-0009: Languages

- Status: accepted · 2026-12-16

## Context
SSMW was English only, with its texts in the view code. It should speak other languages, first Central Kurdish, which
is written from right to left, and a new language should need no code. About 1,500 texts were there already, and the
first-load size budget leaves little room for a library.

## Decision
- **The English text is the key**, as in gettext: `t!("Connect to {server}", server = name)`. Nothing needs a name,
  the code stays readable, and a missing translation falls back to English text instead of a key.
- **One JSON file per language**, loaded at run time before the app mounts. The wasm doesn't grow with languages, and
  English loads nothing.
- **Plural forms** come from the browser (`Intl.PluralRules`), so no CLDR data is shipped.
- **Changing the language loads the page again.** Texts are plain strings instead of signals. Making each one
  reactive would add a subscription per text for something people do once.
- **`cargo xtask locales`** reads the texts out of the Rust token trees and keeps the files in step. A gate in
  `cargo xtask check` fails on stale files, lost placeholders and unmarked words.
- `ssmw-domain` and the other core crates keep returning English. The web app translates their messages with `known`,
  which also finds a text whose values are already filled in.
- **Right to left**: CSS logical properties and `dir` on `<html>`. In such a language each value is put into its text
  between Unicode isolates, so `72 MB` or a path keeps its own order.

## Consequences
- Changing an English text drops its translation: `cargo xtask locales` adds the new one, untranslated.
- Two meanings of one English text need two texts.
- The largest language file has its own size budget (`locale`), outside the first-load total.
- Messages from SQL Server stay in the login's language, and SSMW's server errors stay in English.

## Alternatives rejected
- **`leptos_i18n`, Fluent**: keys to invent for every text, a parser and plural rules in the wasm, and a much larger
  change to the view code.
- **A build per language**: the server would have to pick one, and every lazy chunk would exist once per language.
