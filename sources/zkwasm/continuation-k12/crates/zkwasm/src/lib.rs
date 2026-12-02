#![allow(clippy::too_many_arguments)]
#![allow(clippy::type_complexity)]
#![feature(int_roundings)]
#![feature(stmt_expr_attributes)]
#![feature(trait_upcasting)]

#[cfg(all(feature = "low-k-checked", feature = "continuation", not(feature = "experimental-banked-continuation")))]
compile_error!("low-k-checked currently supports only single-slice, non-continuation proofs");

pub mod checksum;
pub mod circuits;
pub mod error;
pub mod foreign;
pub mod loader;
pub mod runtime;

mod profile;

#[cfg(test)]
pub mod test;

extern crate downcast_rs;

pub extern crate halo2_proofs;
pub extern crate zkwasm_host_circuits;
