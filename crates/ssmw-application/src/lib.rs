//! SSMW application layer: use cases orchestrating the domain through ports (traits) that adapters implement.
//!
//! Ports live in [`ports`]; adapters implement them; `ssmw-host` wires concrete adapters into use cases.

pub mod agent;
pub mod audit;
pub mod auth;
pub mod backups;
pub mod catalog;
pub mod connections;
pub mod diagnostics;
pub mod entra;
mod error;
pub mod explorer;
mod paths;
#[cfg(test)]
mod policy_tests;
pub mod pool;
pub mod ports;
pub mod queries;
pub mod scope;
pub mod scripts;
pub mod security;
pub mod server_admin;
pub mod settings;
pub mod shares;
pub mod targets;
pub mod templates;
#[cfg(test)]
pub(crate) mod testing;
pub mod transfer;
pub mod uploads;
pub mod vault_key;

pub use error::{Error, Result};
