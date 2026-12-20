//! Local, provider-neutral orchestration, with explicit execution budgets.
//! See [`factory::run`] and [`factory::run_controlled`] for the two entry points.
pub mod diffscan;
pub mod factory;
pub mod git;
pub mod providers;
pub mod sandbox;
pub mod team;
