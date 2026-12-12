//! Native ALPN configuration through the public Rama facade, without UA.

#[cfg(any(
    feature = "boring",
    all(
        feature = "rustls",
        any(feature = "aws-lc", feature = "rustls-openssl")
    )
))]
mod tcp;

#[cfg(all(
    feature = "http-backend",
    feature = "dns",
    feature = "tcp",
    any(
        feature = "boring",
        feature = "rustls-aws-lc",
        feature = "rustls-openssl"
    )
))]
#[cfg(feature = "quic")]
mod quic;
