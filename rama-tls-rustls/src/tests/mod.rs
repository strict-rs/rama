#[cfg(any(feature = "aws-lc", feature = "openssl"))]
mod e2e;
#[cfg(any(feature = "aws-lc", feature = "openssl"))]
pub(crate) mod keylog;

#[cfg(not(any(feature = "aws-lc", feature = "openssl")))]
#[test]
fn missing_provider_returns_a_configuration_error() {
    let error = crate::default_crypto_provider().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("install a process-wide Rustls crypto provider")
    );
}
