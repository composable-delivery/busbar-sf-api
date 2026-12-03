//! Host function implementations - organized by API category.
//!
//! These modules contain the business logic for each bridge operation.
//! They are pure async functions that take typed requests and return typed
//! responses. The Extism wiring (memory management, serialization at the
//! ABI boundary) is handled in the parent module.

mod error;

mod binary;
mod collections;
mod composite;
mod consent;
mod embedded_service;
mod knowledge;
mod layouts;
mod list_views;
mod process;
mod quick_actions;
mod rest;
mod scheduler;
mod search;
mod standalone;
mod user_password;

#[cfg(feature = "bulk")]
mod bulk;

#[cfg(feature = "tooling")]
mod tooling;

#[cfg(feature = "metadata")]
mod metadata;

// Re-export error sanitization functions

// Re-export handler functions based on features
pub(crate) use binary::*;
pub(crate) use collections::*;
pub(crate) use composite::*;
pub(crate) use consent::*;
pub(crate) use embedded_service::*;
pub(crate) use knowledge::*;
pub(crate) use layouts::*;
pub(crate) use list_views::*;
pub(crate) use process::*;
pub(crate) use quick_actions::*;
pub(crate) use rest::*;
pub(crate) use scheduler::*;
pub(crate) use search::*;
pub(crate) use standalone::*;
pub(crate) use user_password::*;

#[cfg(feature = "bulk")]
pub(crate) use bulk::*;

#[cfg(feature = "tooling")]
pub(crate) use tooling::*;

#[cfg(feature = "metadata")]
pub(crate) use metadata::*;
