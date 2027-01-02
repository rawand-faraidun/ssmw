//! T-SQL text intelligence for SSMW.
//!
//! Everything here is pure text processing so it runs both on the server and in the browser (WebAssembly):
//! quoting, the lexer, the batch splitter, completion, formatting and the read-only check.

pub mod batch;
pub mod complete;
pub mod diagnostics;
pub mod file;
pub mod format;
pub mod lexer;
mod parameters;
mod quote;
pub mod readonly;
pub mod template;

pub use batch::{Batch, OnError, SplitError, SplitMode, SplitOptions, split_batches};
pub use lexer::{Token, TokenKind, tokenize};
pub use parameters::parameter_defaults;
pub use quote::{MAX_IDENT_LEN, QuoteError, comment_text, quote_ident, quote_string, quote_text};
