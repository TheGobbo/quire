//! The optional Verus driver enables specifications on Rust loops.
#![feature(proc_macro_hygiene)]

mod duplex;
mod fold;
mod orientation;
mod packing;
mod page_range;
mod physical;
mod reading;
#[vstd::prelude::verus_verify]
mod signature;
