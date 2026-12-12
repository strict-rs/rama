//! OpenSSL bindings for Rama's shared native certificate builder.

use crate::dep::openssl as native;
use native::{
    asn1::{Asn1ObjectRef, Asn1OctetString, Asn1StringRef},
    hash::{DigestBytes, hash},
};
use x509_parser::{certificate::X509Certificate, prelude::FromDer as _};

super::native_x509::native_x509!(native, append_extension2, pub(super));

/// Encode a private key in PKCS#8.
fn private_key_pkcs8(key: &PKeyRef<Private>) -> Result<Vec<u8>, ErrorStack> {
    key.private_key_to_pkcs8()
}

/// Sign an EdDSA certificate without prehashing the input.
fn sign_without_digest(
    builder: &mut X509Builder,
    key: &PKeyRef<Private>,
) -> Result<(), ErrorStack> {
    builder.sign(key, MessageDigest::null())
}

/// Generate an Ed25519 signing key.
fn generate_ed25519() -> Result<PKey<Private>, BoxError> {
    PKey::generate_ed25519().context("generate OpenSSL Ed25519 private key")
}

/// Decode an X.509 name attribute as UTF-8.
fn name_as_string(name: &Asn1StringRef) -> Option<String> {
    name.to_string().ok()
}

/// Hash the BIT STRING as encoded in the certificate, without re-encoding its key.
fn public_key_sha1(certificate: &X509Ref) -> Result<DigestBytes, BoxError> {
    let der = certificate.to_der().context("encode CA certificate")?;
    let (_, certificate) = X509Certificate::from_der(&der).context("parse CA certificate")?;
    let public_key_bytes = certificate.public_key().subject_public_key.data.as_ref();
    hash(MessageDigest::sha1(), public_key_bytes)
        .context("compute SHA-1 of CA SubjectPublicKey BIT STRING")
}

/// Wrap a DER-encoded extension value for OpenSSL's X.509 builder.
fn der_extension(oid: &Asn1ObjectRef, der: &[u8]) -> Result<X509Extension, BoxError> {
    let contents = Asn1OctetString::new_from_bytes(der).context("encode X.509 extension bytes")?;
    X509Extension::new_from_der(oid, false, &contents).context("build X.509 extension from DER")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ca_public_key_digest_matches_the_subject_key_identifier() -> Result<(), BoxError> {
        let (certificate, _) = generate_certificate_authority_x509(&SelfSignedCaConfig::default())?;
        let subject_key_id = certificate.subject_key_id().ok_or_else(|| {
            BoxError::from_static_str("generated CA is missing its subject key identifier")
        })?;
        if public_key_sha1(&certificate)?.as_ref() != subject_key_id.as_slice() {
            return Err(BoxError::from_static_str(
                "CA public key digest differs from its key identifier",
            ));
        }
        Ok(())
    }

    #[test]
    fn generated_ca_signs_with_ed25519_and_p521() -> Result<(), BoxError> {
        for (key_kind, expected_signature) in [
            (
                CertificateKeyKind::Ed25519,
                Nid::from_raw(Id::ED25519.as_raw()),
            ),
            (CertificateKeyKind::EcP521, Nid::ECDSA_WITH_SHA512),
        ] {
            let (ca, ca_key) = generate_certificate_authority_x509(&SelfSignedCaConfig {
                key_kind,
                ..Default::default()
            })?;
            let (leaf, _) = build_leaf_certificate(
                &LeafCertRequest::default(),
                Some((&ca, &ca_key)),
                LeafCertUsage::ServerAuth,
            )?;
            if leaf.signature_algorithm().object().nid() != expected_signature {
                return Err(BoxError::from_static_str(
                    "leaf used the wrong signature algorithm",
                ));
            }
            let other_key = generate_certificate_key(key_kind)?;
            if !leaf.verify(&ca_key)? || leaf.verify(&other_key)? {
                return Err(BoxError::from_static_str(
                    "leaf signature must match the issuing CA key",
                ));
            }
        }
        Ok(())
    }
}
