//! Tests for client QUIC connections.

mod classify;

#[cfg(feature = "boring")]
mod ech;

#[cfg(any(
    feature = "boring",
    feature = "rustls-aws-lc",
    feature = "rustls-openssl"
))]
mod connector;
#[cfg(any(
    feature = "boring",
    feature = "rustls-aws-lc",
    feature = "rustls-openssl"
))]
mod endpoint;
