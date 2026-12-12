//! Local, single-user catalog. Boards and models own separate network clients.
//! Publication, profiles and search use one SQLite database.
pub mod catalog;
pub mod model;
pub mod roles;

pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
pub mod boards;
pub mod engine;
pub mod publish;
pub mod search;
pub mod store;

#[cfg(feature = "models")]
pub mod matching;
#[cfg(feature = "models")]
pub mod models;
#[cfg(feature = "models")]
pub mod profile;
#[cfg(feature = "models")]
pub mod qualifications;
#[cfg(feature = "models")]
pub mod retrieval;

#[cfg(feature = "models")]
pub mod agent;
#[cfg(feature = "models")]
pub mod daily;
