//! hcukOS for Avalon Nano 3S (v0.1.0-beta.11).
//! Based on IxTechCrypto/mujina (GPL-3.0-or-later).
//! Designed, directed, and hardware-tested by @HashChaserUK · Built with Grok Bot

pub mod cgminer;
pub mod hashwatcher;
pub mod hrhist;
pub mod coin;
pub mod fwsafety;
pub mod level;
pub mod pools;
pub mod runtime;
pub mod sched;
pub mod stats;
pub mod store;
pub mod swarm;
pub mod web;

#[cfg(test)]
mod beta11_tests;
