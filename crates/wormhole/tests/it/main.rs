//! Every integration test in one binary: one link, not one per file.

mod common;

mod alphaca_hook;
mod approval;
mod base_layouts;
mod build;
mod claim;
mod exit_codes;
mod gc;
mod init;
#[cfg(feature = "kernel-tests")]
mod kernel;
mod lifecycle;
mod manifests;
mod panel;
mod product;
mod ps;
mod roles;
mod secrets;
mod ssh;
mod start;
mod stop;
mod wiki;
