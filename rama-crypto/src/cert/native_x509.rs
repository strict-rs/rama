//! Shared certificate construction for the native X.509 APIs.

macro_rules! native_x509 {
    ($backend:ident, $append_extension:ident, $api:vis) => {
        use super::{
            CanonicalIdentity, CertificateAuthorityData, CertificateKeyKind, CertificateSubject,
            CertificateValidity, GeneratedServerAuthConfig, LeafCertRequest, LeafCertUsage,
            SelfSignedCaConfig, unique_canonical_identities, validate_certificate_lifetime,
            validate_leaf_request,
        };
        use crate::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        use rama_core::error::{BoxError, BoxErrorExt as _, ErrorContext};
        use std::time::{SystemTime, UNIX_EPOCH};
        use $backend::{
            asn1::{Asn1Object, Asn1Time},
            bn::{BigNum, MsbOption},
            ec::{EcGroup, EcKey},
            error::ErrorStack,
            hash::MessageDigest,
            nid::Nid,
            pkey::{Id, PKey, PKeyRef, Private},
            rsa::Rsa,
            x509::{
                X509, X509Builder, X509Extension, X509NameBuilder, X509Ref,
                extension::{
                    AuthorityKeyIdentifier, BasicConstraints, ExtendedKeyUsage, KeyUsage,
                    SubjectAlternativeName, SubjectKeyIdentifier,
                },
            },
        };

        pub(super) fn generate_server_auth(
            config: GeneratedServerAuthConfig,
        ) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), BoxError> {
            match config {
                GeneratedServerAuthConfig::SelfSignedLeaf(request) => {
                    let (cert, key) = generate_self_signed_leaf_x509(&request)?;
                    Ok((vec![serialize_cert(&cert)?], serialize_key(&key)?))
                }
                GeneratedServerAuthConfig::GeneratedCa { ca, leaf } => {
                    let ca = generate_certificate_authority(ca)?;
                    issue_certificate_authority_leaf(&ca, leaf)
                }
            }
        }

        fn serialize_cert(cert: &X509Ref) -> Result<CertificateDer<'static>, BoxError> {
            Ok(CertificateDer::from(
                cert.to_der().context("serialize certificate to DER")?,
            ))
        }

        fn serialize_key(key: &PKeyRef<Private>) -> Result<PrivateKeyDer<'static>, BoxError> {
            Ok(PrivatePkcs8KeyDer::from(
                private_key_pkcs8(key).context("serialize private key to PKCS#8 DER")?,
            )
            .into())
        }

        pub(super) fn validate_certificate_authority_key(
            certificate: &CertificateDer<'_>,
            private_key: &PrivateKeyDer<'_>,
        ) -> Result<(), BoxError> {
            let certificate =
                X509::from_der(certificate.as_ref()).context("parse CA certificate")?;
            let private_key = PKey::private_key_from_der(private_key.secret_der())
                .context("parse CA private key")?;
            let public_key = certificate.public_key().context("read CA public key")?;
            if !private_key.public_eq(&public_key) {
                return Err(BoxError::from_static_str(
                    "certificate authority private key does not match its certificate",
                ));
            }
            Ok(())
        }

        pub(super) fn validate_certificate_authority_chain(
            certificate_chain: &[CertificateDer<'_>],
        ) -> Result<(), BoxError> {
            for pair in certificate_chain.windows(2) {
                let child =
                    X509::from_der(pair[0].as_ref()).context("parse child CA certificate")?;
                let parent =
                    X509::from_der(pair[1].as_ref()).context("parse parent CA certificate")?;
                let parent_key = parent.public_key().context("read parent CA public key")?;
                if !child
                    .verify(&parent_key)
                    .context("verify child CA certificate signature")?
                {
                    return Err(BoxError::from_static_str(
                        "certificate authority chain signature verification failed",
                    ));
                }
            }
            Ok(())
        }

        $api fn generate_certificate_authority(
            config: SelfSignedCaConfig,
        ) -> Result<CertificateAuthorityData, BoxError> {
            let (cert, key) = generate_certificate_authority_x509(&config)?;
            CertificateAuthorityData::try_new(vec![serialize_cert(&cert)?], serialize_key(&key)?)
        }

        $api fn issue_certificate_authority_leaf(
            ca: &CertificateAuthorityData,
            request: LeafCertRequest,
        ) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), BoxError> {
            issue_certificate_authority_leaf_with_usage(ca, request, LeafCertUsage::ServerAuth)
        }

        pub(super) fn issue_certificate_authority_leaf_with_usage(
            ca: &CertificateAuthorityData,
            request: LeafCertRequest,
            usage: LeafCertUsage,
        ) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), BoxError> {
            let issuer = ca.certificate_chain.first().ok_or_else(|| {
                BoxError::from_static_str("certificate authority chain cannot be empty")
            })?;
            let issuer = X509::from_der(issuer.as_ref()).context("parse issuing CA certificate")?;
            let issuer_key = PKey::private_key_from_der(ca.private_key.secret_der())
                .context("parse issuing CA private key")?;
            let issuer_public_key = issuer.public_key().context("read issuing CA public key")?;
            if !issuer_key.public_eq(&issuer_public_key) {
                return Err(BoxError::from_static_str(
                    "certificate authority private key does not match its certificate",
                ));
            }

            let (leaf, leaf_key) =
                build_leaf_certificate(&request, Some((&issuer, &issuer_key)), usage)?;
            let mut chain = Vec::with_capacity(ca.certificate_chain.len() + 1);
            chain.push(serialize_cert(&leaf)?);
            chain.extend(ca.certificate_chain.iter().cloned());
            Ok((chain, serialize_key(&leaf_key)?))
        }

        /// Build an `AuthorityKeyIdentifier` extension whose `keyIdentifier` is derived from
        /// the CA's public key per RFC 5280 §4.2.1.2 method (1): SHA-1 of the SubjectPublicKey
        /// BIT STRING contents. Used as a fallback when the CA certificate carries no SKI extension.
        $api fn aki_from_ca_pubkey_keyid(ca_cert: &X509Ref) -> Result<X509Extension, BoxError> {
            let digest = public_key_sha1(ca_cert)?;
            let keyid = <&[u8; 20]>::try_from(digest.as_ref())
                .context("SHA-1 key identifier must be 20 bytes")?;

            // SEQUENCE (22 bytes) containing [0] IMPLICIT OCTET STRING (20 bytes).
            let payload = [0x30, 22, 0x80, 20].into_iter().chain(*keyid).collect::<Vec<_>>();

            // 2.5.29.35 = id-ce-authorityKeyIdentifier
            let aki_oid = Asn1Object::from_str("2.5.29.35")
                .context("construct AuthorityKeyIdentifier OID object")?;
            der_extension(aki_oid.as_ref(), &payload)
        }

        /// Message digest to use when signing a certificate with `key`.
        ///
        /// - `None` for EdDSA (Ed25519 / Ed448): a "pure" scheme that signs the message
        ///   directly instead of a prehash, so `X509_sign` takes no digest.
        /// - ECDSA pairs the digest to the curve strength (P-384 → SHA-384,
        ///   P-521 → SHA-512), per common practice / CA-Browser-Forum guidance; an
        ///   unnamed (explicit-parameter) curve falls back to SHA-256.
        /// - Everything else (RSA, RSA-PSS, DSA) signs over SHA-256.
        fn signing_digest_for(key: &PKeyRef<Private>) -> Option<MessageDigest> {
            match key.id() {
                Id::ED25519 | Id::ED448 => None,
                Id::EC => Some(
                    match key.ec_key().ok().and_then(|ec| ec.group().curve_name()) {
                        Some(Nid::SECP521R1) => MessageDigest::sha512(),
                        Some(Nid::SECP384R1) => MessageDigest::sha384(),
                        _ => MessageDigest::sha256(),
                    },
                ),
                _ => Some(MessageDigest::sha256()),
            }
        }

        /// Sign `builder` with `key`, using the digest [`signing_digest_for`] picks.
        fn sign_x509(builder: &mut X509Builder, key: &PKeyRef<Private>) -> Result<(), ErrorStack> {
            match signing_digest_for(key) {
                Some(digest) => builder.sign(key, digest),
                None => sign_without_digest(builder, key),
            }
        }

        /// Generate a fresh private key of the requested [`CertificateKeyKind`].
        fn generate_certificate_key(kind: CertificateKeyKind) -> Result<PKey<Private>, BoxError> {
            fn ec(curve: Nid) -> Result<PKey<Private>, BoxError> {
                let group = EcGroup::from_curve_name(curve)
                    .context("create EC group for self-signed key")?;
                let ec_key =
                    EcKey::generate(&group).context("generate EC key for self-signed key")?;
                PKey::from_ec_key(ec_key).context("create private key from generated EC key")
            }

            match kind {
                CertificateKeyKind::Rsa2048 => {
                    let rsa = Rsa::generate(2048).context("generate 2048-bit RSA key")?;
                    PKey::from_rsa(rsa).context("create private key from 2048-bit RSA key")
                }
                CertificateKeyKind::Rsa4096 => {
                    let rsa = Rsa::generate(4096).context("generate 4096-bit RSA key")?;
                    PKey::from_rsa(rsa).context("create private key from 4096-bit RSA key")
                }
                CertificateKeyKind::EcP256 => ec(Nid::X9_62_PRIME256V1),
                CertificateKeyKind::EcP384 => ec(Nid::SECP384R1),
                CertificateKeyKind::EcP521 => ec(Nid::SECP521R1),
                CertificateKeyKind::Ed25519 => generate_ed25519(),
            }
        }

        fn validity_times(validity: CertificateValidity) -> Result<(Asn1Time, Asn1Time), BoxError> {
            validate_certificate_lifetime(validity.lifetime)?;
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .context("read system time for certificate validity")?;
            let not_before = now
                .checked_sub(validity.not_before_skew)
                .unwrap_or_default();
            let not_after = not_before.checked_add(validity.lifetime).ok_or_else(|| {
                BoxError::from_static_str("certificate validity overflows system time")
            })?;
            let not_before = not_before
                .as_secs()
                .try_into()
                .context("certificate notBefore exceeds platform time_t")?;
            let not_after = not_after
                .as_secs()
                .try_into()
                .context("certificate notAfter exceeds platform time_t")?;
            Ok((
                Asn1Time::from_unix(not_before).context("create certificate notBefore")?,
                Asn1Time::from_unix(not_after).context("create certificate notAfter")?,
            ))
        }

        fn append_subject(
            builder: &mut X509NameBuilder,
            subject: &CertificateSubject,
            inherited_organisation: Option<&str>,
        ) -> Result<bool, BoxError> {
            let mut empty = true;
            if let Some(organisation) = subject
                .organisation_name
                .as_deref()
                .or(inherited_organisation)
            {
                builder
                    .append_entry_by_nid(Nid::ORGANIZATIONNAME, organisation)
                    .context("append organisation name to certificate subject")?;
                empty = false;
            }
            if let Some(common_name) = subject.common_name.as_deref() {
                builder
                    .append_entry_by_nid(Nid::COMMONNAME, common_name)
                    .context("append common name to certificate subject")?;
                empty = false;
            }
            Ok(empty)
        }

        fn generate_self_signed_leaf_x509(
            request: &LeafCertRequest,
        ) -> Result<(X509, PKey<Private>), BoxError> {
            let mut request = request.clone();
            if request.config.subject.organisation_name.is_none()
                && request.config.subject.common_name.is_none()
            {
                request.config.subject.organisation_name = Some("Anonymous".to_owned());
            }
            build_leaf_certificate(&request, None, LeafCertUsage::ServerAuth)
        }

        /// Generate the self-signed client certificate used by the Rustls adapter.
        #[cfg(all(feature = "openssl", not(feature = "aws-lc")))]
        pub(super) fn self_signed_client_auth()
        -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), BoxError> {
            let mut request = LeafCertRequest {
                config: Default::default(),
                identities: Vec::new(),
            };
            request.config.subject.common_name = Some("rcgen self signed cert".to_owned());
            let (certificate, key) =
                build_leaf_certificate(&request, None, LeafCertUsage::ClientAuth)?;
            Ok((vec![serialize_cert(&certificate)?], serialize_key(&key)?))
        }

        fn build_leaf_certificate(
            request: &LeafCertRequest,
            issuer: Option<(&X509, &PKey<Private>)>,
            usage: LeafCertUsage,
        ) -> Result<(X509, PKey<Private>), BoxError> {
            validate_leaf_request(request, usage)?;
            let privkey = generate_certificate_key(request.config.key_kind)?;

            let inherited_organisation = issuer.and_then(|(ca_cert, _)| {
                ca_cert
                    .subject_name()
                    .entries_by_nid(Nid::ORGANIZATIONNAME)
                    .next()
                    .and_then(|entry| name_as_string(entry.data()))
            });
            let mut request = request.clone();
            if let Some((ca_cert, _)) = issuer {
                if request.config.subject.organisation_name.is_none() {
                    request
                        .config
                        .subject
                        .organisation_name
                        .clone_from(&inherited_organisation);
                }
                let issuer_has_common_name = ca_cert
                    .subject_name()
                    .entries_by_nid(Nid::COMMONNAME)
                    .next()
                    .is_some();
                super::keep_leaf_subject_apart_from_issuer(
                    &mut request,
                    inherited_organisation.as_deref(),
                    issuer_has_common_name,
                );
            }
            let request = &request;

            let mut x509_name = X509NameBuilder::new().context("create x509 name builder")?;
            let empty_subject = append_subject(&mut x509_name, &request.config.subject, None)?;
            let x509_name = x509_name.build();

            let mut cert_builder = X509::builder().context("create x509 (cert) builder")?;
            cert_builder
                .set_version(2)
                .context("x509 cert builder: set version = 2")?;
            let serial_number = {
                let mut serial =
                    BigNum::new().context("x509 cert builder: create big num (serial")?;
                serial
                    .rand(159, MsbOption::MAYBE_ZERO, false)
                    .context("x509 cert builder: randomise serial number (big num)")?;
                serial
                    .to_asn1_integer()
                    .context("x509 cert builder: convert serial to ASN1 integer")?
            };
            cert_builder
                .set_serial_number(&serial_number)
                .context("x509 cert builder: set serial number")?;
            cert_builder
                .set_issuer_name(
                    issuer
                        .map(|(ca_cert, _)| ca_cert.subject_name())
                        .unwrap_or_else(|| x509_name.as_ref()),
                )
                .context("x509 cert builder: set issuer name")?;
            cert_builder
                .set_subject_name(&x509_name)
                .context("x509 cert builder: set subject name")?;
            cert_builder
                .set_pubkey(&privkey)
                .context("x509 cert builder: set public key using private key (ref)")?;
            let (not_before, not_after) = validity_times(request.config.validity)?;
            let not_before_ref = issuer
                .map(|(ca_cert, _)| ca_cert.not_before())
                .filter(|ca_not_before| not_before.as_ref() < *ca_not_before)
                .unwrap_or_else(|| not_before.as_ref());
            let not_after_ref = issuer
                .map(|(ca_cert, _)| ca_cert.not_after())
                .filter(|ca_not_after| not_after.as_ref() > *ca_not_after)
                .unwrap_or_else(|| not_after.as_ref());
            if not_before_ref >= not_after_ref {
                return Err(BoxError::from_static_str(
                    "certificate authority validity cannot contain requested leaf validity",
                ));
            }
            cert_builder
                .set_not_before(not_before_ref)
                .context("x509 cert builder: set leaf notBefore")?;
            cert_builder
                .set_not_after(not_after_ref)
                .context("x509 cert builder: set leaf notAfter")?;

            cert_builder
                .$append_extension(
                    BasicConstraints::new()
                        .build()
                        .context("x509 cert builder: build basic constraints")?
                        .as_ref(),
                )
                .context("x509 cert builder: add basic constraints as x509 extension")?;
            let mut key_usage = KeyUsage::new();
            key_usage.critical().digital_signature();
            if usage == LeafCertUsage::ServerAuth && privkey.id() == Id::RSA {
                key_usage.key_encipherment();
            }
            cert_builder
                .$append_extension(
                    key_usage
                        .build()
                        .context("x509 cert builder: create key usage")?
                        .as_ref(),
                )
                .context("x509 cert builder: add key usage x509 extension")?;

            let mut extended_usage = ExtendedKeyUsage::new();
            match usage {
                LeafCertUsage::ServerAuth => extended_usage.server_auth(),
                LeafCertUsage::ClientAuth => extended_usage.client_auth(),
            };
            cert_builder
                .$append_extension(
                    extended_usage
                        .build()
                        .context("x509 cert builder: create extended key usage")?
                        .as_ref(),
                )
                .context("x509 cert builder: add extended key usage")?;

            if !request.identities.is_empty() {
                let mut subject_alt_name = SubjectAlternativeName::new();
                if empty_subject {
                    subject_alt_name.critical();
                }
                for identity in unique_canonical_identities(&request.identities) {
                    match identity {
                        CanonicalIdentity::Dns(domain) => {
                            subject_alt_name.dns(domain.as_str());
                        }
                        CanonicalIdentity::Ip(ip) => {
                            subject_alt_name.ip(&ip.to_string());
                        }
                    }
                }
                let subject_alt_name = subject_alt_name
                    .build(
                        &cert_builder.x509v3_context(issuer.map(|(cert, _)| cert.as_ref()), None),
                    )
                    .context("x509 cert builder: build subject alt name")?;

                cert_builder
                    .$append_extension(subject_alt_name.as_ref())
                    .context("x509 cert builder: add subject alt name")?;
            }

            let subject_key_identifier = SubjectKeyIdentifier::new()
                .build(&cert_builder.x509v3_context(issuer.map(|(cert, _)| cert.as_ref()), None))
                .context("x509 cert builder: build subject key id")?;
            cert_builder
                .$append_extension(subject_key_identifier.as_ref())
                .context("x509 cert builder: add subject key id x509 extension")?;

            if let Some((ca_cert, _)) = issuer
                && ca_cert.subject_key_id().is_some()
            {
                let auth_key_identifier = AuthorityKeyIdentifier::new()
                    .keyid(false)
                    .issuer(false)
                    .build(&cert_builder.x509v3_context(Some(ca_cert), None))
                    .context("x509 cert builder: build auth key id")?;
                cert_builder
                    .$append_extension(auth_key_identifier.as_ref())
                    .context("x509 cert builder: set auth key id extension")?;
            } else if let Some((ca_cert, _)) = issuer {
                let auth_key_identifier = aki_from_ca_pubkey_keyid(ca_cert)?;
                cert_builder
                    .$append_extension(auth_key_identifier.as_ref())
                    .context("x509 cert builder: set derived auth key id extension")?;
            }

            let signing_key = issuer.map(|(_, key)| key).unwrap_or(&privkey);
            sign_x509(&mut cert_builder, signing_key).context("x509 cert builder: sign cert")?;

            let cert = cert_builder.build();

            Ok((cert, privkey))
        }

        /// Generate a self-signed certificate authority.
        $api fn generate_certificate_authority_x509(
            config: &SelfSignedCaConfig,
        ) -> Result<(X509, PKey<Private>), BoxError> {
            let privkey = generate_certificate_key(config.key_kind)?;

            let mut x509_name = X509NameBuilder::new().context("create x509 name builder")?;
            let default_organisation = (config.subject.organisation_name.is_none()
                && config.subject.common_name.is_none())
            .then_some("Anonymous");
            if append_subject(&mut x509_name, &config.subject, default_organisation)? {
                return Err(BoxError::from_static_str(
                    "certificate authority subject cannot be empty",
                ));
            }

            let x509_name = x509_name.build();

            let mut ca_cert_builder = X509::builder().context("create x509 (cert) builder")?;
            ca_cert_builder
                .set_version(2)
                .context("x509 cert builder: set version = 2")?;
            let serial_number = {
                let mut serial =
                    BigNum::new().context("x509 cert builder: create big num (serial")?;
                serial
                    .rand(159, MsbOption::MAYBE_ZERO, false)
                    .context("x509 cert builder: randomise serial number (big num)")?;
                serial
                    .to_asn1_integer()
                    .context("x509 cert builder: convert serial to ASN1 integer")?
            };
            ca_cert_builder
                .set_serial_number(&serial_number)
                .context("x509 cert builder: set serial number")?;
            ca_cert_builder
                .set_subject_name(&x509_name)
                .context("x509 cert builder: set subject name")?;
            ca_cert_builder
                .set_issuer_name(&x509_name)
                .context("x509 cert builder: set issuer (self-signed")?;
            ca_cert_builder
                .set_pubkey(&privkey)
                .context("x509 cert builder: set public key using private key (ref)")?;
            let (not_before, not_after) = validity_times(config.validity)?;
            ca_cert_builder
                .set_not_before(&not_before)
                .context("x509 cert builder: set CA notBefore")?;
            ca_cert_builder
                .set_not_after(&not_after)
                .context("x509 cert builder: set CA notAfter")?;

            ca_cert_builder
                .$append_extension(
                    BasicConstraints::new()
                        .critical()
                        .ca()
                        .build()
                        .context("x509 cert builder: build basic constraints")?
                        .as_ref(),
                )
                .context("x509 cert builder: add basic constraints as x509 extension")?;
            ca_cert_builder
                .$append_extension(
                    KeyUsage::new()
                        .critical()
                        .key_cert_sign()
                        .crl_sign()
                        .build()
                        .context("x509 cert builder: create key usage")?
                        .as_ref(),
                )
                .context("x509 cert builder: add key usage x509 extension")?;

            let subject_key_identifier = SubjectKeyIdentifier::new()
                .build(&ca_cert_builder.x509v3_context(None, None))
                .context("x509 cert builder: build subject key id")?;
            ca_cert_builder
                .$append_extension(subject_key_identifier.as_ref())
                .context("x509 cert builder: add subject key id x509 extension")?;

            sign_x509(&mut ca_cert_builder, &privkey).context("x509 cert builder: sign cert")?;

            let cert = ca_cert_builder.build();

            Ok((cert, privkey))
        }
    };
}

pub(super) use native_x509;
