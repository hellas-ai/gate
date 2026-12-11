#![recursion_limit = "256"]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
pub mod apple;
pub mod apply;
#[cfg(any(all(feature = "desktop", target_os = "macos"), all(test, unix)))]
mod cli_install;
pub mod clients;
mod codex;
#[cfg(feature = "desktop")]
pub mod commands;
pub mod contacts;
pub mod control;
pub mod credentials;
pub mod dto;
pub mod error;
pub mod gateway;
pub mod history;
pub mod identity;
#[cfg(test)]
mod integration_tests;
mod mutations;
pub mod paid;
pub mod passkey;
pub mod period;
pub mod provider_identity;
pub mod provider_setup;
pub mod run;
pub mod state;
#[cfg(test)]
pub(crate) mod test_support;
pub mod vault;
