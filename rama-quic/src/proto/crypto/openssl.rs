//! OpenSSL protection for QUIC address tokens and Retry integrity.

use rama_crypto::dep::openssl::{
    error::ErrorStack,
    md::Md,
    pkey::Id,
    pkey_ctx::PkeyCtx,
    symm::{Cipher, decrypt_aead, encrypt_aead},
};
use rama_quic_proto::crypto::CryptoError;
use zeroize::Zeroizing;

use super::{AeadKey, HandshakeTokenKey};

const TAG_SIZE: usize = 16;
const TOKEN_NONCE: [u8; 12] = [0; 12];

/// Material used to derive a different key for each address token.
pub(crate) struct TokenKey(Zeroizing<Vec<u8>>);

impl TokenKey {
    /// Store the input material until token-specific key derivation.
    pub(crate) fn from_material(material: &[u8]) -> Self {
        Self(Zeroizing::new(material.to_vec()))
    }
}

impl HandshakeTokenKey for TokenKey {
    fn aead_from_hkdf(&self, random_bytes: &[u8]) -> Result<Box<dyn AeadKey>, CryptoError> {
        check_length(self.0.len())?;
        check_length(random_bytes.len())?;
        let mut context = PkeyCtx::new_id(Id::HKDF).map_err(crypto_error)?;
        context.derive_init().map_err(crypto_error)?;
        context.set_hkdf_md(Md::sha256()).map_err(crypto_error)?;
        context.set_hkdf_salt(&[0; 32]).map_err(crypto_error)?;
        context.set_hkdf_key(&self.0).map_err(crypto_error)?;
        context.add_hkdf_info(random_bytes).map_err(crypto_error)?;
        let mut key = Zeroizing::new([0; 32]);
        let written = context.derive(Some(&mut *key)).map_err(crypto_error)?;
        if written != key.len() {
            return Err(CryptoError::new());
        }
        Ok(Box::new(TokenAead(key)))
    }
}

/// The AES-256-GCM key for one address token.
struct TokenAead(Zeroizing<[u8; 32]>);

impl AeadKey for TokenAead {
    fn seal(&self, data: &mut Vec<u8>, additional_data: &[u8]) -> Result<(), CryptoError> {
        check_length(data.len())?;
        check_length(additional_data.len())?;
        let mut tag = [0; TAG_SIZE];
        let encrypted = encrypt_aead(
            Cipher::aes_256_gcm(),
            &*self.0,
            Some(&TOKEN_NONCE),
            additional_data,
            data,
            &mut tag,
        )
        .map_err(crypto_error)?;
        *data = encrypted;
        data.extend_from_slice(&tag);
        Ok(())
    }

    fn open<'a>(
        &self,
        data: &'a mut [u8],
        additional_data: &[u8],
    ) -> Result<&'a mut [u8], CryptoError> {
        check_length(data.len())?;
        check_length(additional_data.len())?;
        let split = data
            .len()
            .checked_sub(TAG_SIZE)
            .ok_or_else(CryptoError::new)?;
        let (encrypted, tag) = data
            .split_at_mut_checked(split)
            .ok_or_else(CryptoError::new)?;
        let plaintext = decrypt_aead(
            Cipher::aes_256_gcm(),
            &*self.0,
            Some(&TOKEN_NONCE),
            additional_data,
            encrypted,
            tag,
        )
        .map_err(crypto_error)?;
        if plaintext.len() != encrypted.len() {
            return Err(CryptoError::new());
        }
        encrypted.copy_from_slice(&plaintext);
        Ok(encrypted)
    }
}

/// Compute the RFC 9001 Retry tag using the version's fixed key and nonce.
#[cfg(all(feature = "rustls-openssl", not(feature = "aws-lc")))]
pub(super) fn retry_tag(
    key: &[u8; 16],
    nonce: &[u8; 12],
    packet: &[u8],
) -> Result<[u8; TAG_SIZE], CryptoError> {
    check_length(packet.len())?;
    let mut tag = [0; TAG_SIZE];
    encrypt_aead(
        Cipher::aes_128_gcm(),
        key,
        Some(nonce),
        packet,
        &[],
        &mut tag,
    )
    .map_err(crypto_error)?;
    Ok(tag)
}

/// OpenSSL's safe wrappers use C integer lengths for these calls.
fn check_length(length: usize) -> Result<(), CryptoError> {
    i32::try_from(length)
        .map(drop)
        .map_err(|_error| CryptoError::new())
}

/// QUIC's token boundary exposes an opaque cryptographic error.
fn crypto_error(_: ErrorStack) -> CryptoError {
    CryptoError::new()
}
