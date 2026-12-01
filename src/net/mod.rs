//! The network: the pinned certificate, requests to a paired computer, its stream, pairing.
pub mod client;
pub mod pair;
pub mod stream;
pub mod tls;

pub use client::{Client, Error, Paired};
