//! Kojo Core: the vendor-free heart of the Kojo software factory.
//!
//! Core owns the protocol (work items, specs, leases, verdicts, proofs, merge packets),
//! the one repo config (`kojo.json`), deterministic gates, the tamper-proof guard and the
//! hash-pinned skill installer. Every peripheral (agent runtime, VCS host, tracker,
//! preview host, queue, signal source) sits behind one of seven adapter slots.
//! Core logic never branches on a vendor name; vendor knowledge lives only as data in
//! [`adapters::CATALOG`].

pub mod adapters;
pub mod baseline;
pub mod cmux;
pub mod config;
pub mod context;
pub mod detect;
pub mod diff;
pub mod environment;
pub mod gates;
pub mod git;
pub mod glob;
pub mod guard;
pub mod hooks;
pub mod host_request;
pub mod install;
pub mod lint;
pub mod post_guard;
pub mod preflight;
pub mod profiles;
pub mod protocol;
pub mod report;
pub mod routines;
pub mod sandbox;
pub mod schema;
pub mod shell;
pub mod station_models;
pub mod stations;
pub mod try_run;

/// The repo config file name. Always at the repo root.
pub const CONFIG_NAME: &str = "kojo.json";
/// Current config contract version written by `kojo init`.
pub const SCHEMA_VERSION: &str = "2.0.0";
/// Every config version this build reads.
pub const SUPPORTED_SCHEMA_VERSIONS: [&str; 3] = ["1.0.0", "1.1.0", "2.0.0"];
/// Kojo version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
