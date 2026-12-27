//! T-SQL script generation: Script As, Generate Scripts and administrative intents (backup, restore, security, ...)
//! compiled to reviewable scripts. Pure functions, WASM-safe.

pub mod agent_objects;
pub mod alter;
pub mod backup;
pub mod compare;
pub mod configure;
pub mod credential;
pub mod data;
pub mod data_security;
pub mod database;
mod dml;
pub mod edit;
pub mod governor;
pub mod history;
pub mod import;
pub mod job;
pub mod job_script;
pub mod linked;
pub mod login;
pub mod mail;
pub mod maintenance;
pub mod module;
pub mod object;
pub mod permission;
pub mod plan;
pub mod principal;
pub mod query_options;
pub mod restore;
pub mod role;
pub mod rows;
pub mod schema;
pub mod select;
pub mod table;
pub mod user;
pub mod whole;
pub mod xevents;
