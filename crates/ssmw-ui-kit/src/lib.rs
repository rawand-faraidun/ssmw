//! Leptos UI components shared by SSMW's screens. Nothing here knows about SQL Server or the protocol: components
//! take plain data and callbacks. Styles live with the app's stylesheet (`apps/ui/styles/main.css`).

#![allow(unreachable_pub, reason = "Leptos #[component] expands to `pub` items")]
#![allow(clippy::needless_pass_by_value, reason = "Leptos component props are taken by value")]

#[macro_use]
pub mod i18n;

pub mod confirm;
pub mod dialog;
pub mod focus;
pub mod icon;
pub mod keys;
pub mod menu;
pub mod rows;
pub mod table;
pub mod tabs;

pub use confirm::{Confirm, ConfirmHost, Place, Question, Tone, use_confirm};
pub use dialog::Dialog;
pub use focus::{focused, refocus, row_keys, takes_focus, takes_focus_if};
pub use i18n::{known, rtl, start_edge, toward, tr, tr_dyn};
pub use icon::{Mark, icon};
pub use keys::{key_label, write_keys_with};
pub use menu::{Menu, MenuItem};
pub use rows::KeyedRows;
pub use table::{HeadColumn, Sort, SortHead, SortKey, next_sort, sort_rows};
pub use tabs::tab_keys;
