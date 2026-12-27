//! SSMW domain model.
//!
//! Pure types shared by the server and the browser (compiled to WebAssembly). No I/O, no async runtime,
//! no clocks: anything that touches the outside world is a port in `ssmw-application`.

pub mod activity;
pub mod agent;
pub mod agent_objects;
pub mod audit;
pub mod backup;
pub mod connection;
pub mod connection_string;
pub mod credential;
pub mod data_security;
pub mod database;
pub mod database_user;
pub mod design;
pub mod diagram;
pub mod edit;
pub mod entra;
pub mod governor;
mod id;
pub mod identity;
pub mod keys;
pub mod linked;
pub mod logs;
pub mod mail;
pub mod metadata;
pub mod objects;
pub mod outline;
pub mod permissions;
pub mod plan;
pub mod query;
pub mod querystore;
pub mod reports;
pub mod roles;
pub mod schemas;
pub mod scripts;
mod secret;
pub mod security;
pub mod server;
mod server_address;
pub mod settings;
mod text;
pub mod xevents;

pub use id::{ApiTokenId, GroupId, Id, LoginProfileId, RegistrationId, UserId};
pub use secret::Secret;
pub use server_address::{ServerAddress, ServerAddressError};
pub use text::{Name, NameError};

/// Milliseconds since the Unix epoch (UTC). Produced by the `Clock` port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Timestamp(pub i64);
