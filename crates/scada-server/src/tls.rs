//! TLS of the LAN route (design §5.1; S9b-4a).
//!
//! The server makes its own self-signed certificate when the LAN listener is
//! enabled and keeps it in the profile ([`LAN_CERTIFICATE_FILE`]). A
//! terminal does not ask a CA: it pins the SHA-256 of the certificate's DER
//! ([`CertificateFingerprint`]) and refuses any other certificate during the
//! handshake, before a byte of HTTP is sent, so a wrong server never sees a
//! terminal key, a subscription or a write (`certificate_mismatch`).
//!
//! A browser cannot pin: it asks for the server by name and gets the
//! certificate of `browser_tls.rs` instead.
//!
//! Every TLS config here uses the aws-lc-rs provider explicitly: the
//! workspace builds rustls with both aws-lc-rs and ring, so no process
//! default can be relied on.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{aws_lc_rs, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::error::{ErrorCode, ServerError};
use crate::profile::write_private_atomically;

/// File of the LAN listener's certificate and private key inside the profile
/// directory. One file, replaced atomically, so the two never disagree.
pub const LAN_CERTIFICATE_FILE: &str = "lan-certificate.json";
const LAN_CERTIFICATE_TMP_FILE: &str = "lan-certificate.json.tmp";
const FORMAT_VERSION: u64 = 1;
/// The name the self-signed certificate is issued to. Terminals do not check
/// it (they pin the fingerprint); it only names the certificate.
const CERTIFICATE_NAME: &str = "temp-scada-server";
/// The only application protocol: the router serves HTTP/1.1 (and the
/// WebSocket upgrade over it).
const ALPN_HTTP1: &[u8] = b"http/1.1";

/// The SHA-256 of a certificate's DER. Shown and stored as 32 upper-case
/// hexadecimal pairs separated by colons (`AB:CD:…`); read with or without
/// the colons (and blanks), in either case.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CertificateFingerprint([u8; 32]);

impl CertificateFingerprint {
    /// The fingerprint of the certificate `der`.
    pub fn of(der: &[u8]) -> Self {
        Self(Sha256::digest(der).into())
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for CertificateFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(":")?;
            }
            write!(f, "{byte:02X}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for CertificateFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CertificateFingerprint({self})")
    }
}

impl FromStr for CertificateFingerprint {
    type Err = ServerError;

    fn from_str(text: &str) -> Result<Self, ServerError> {
        let digits: Vec<u8> = text
            .bytes()
            .filter(|b| *b != b':' && !b.is_ascii_whitespace())
            .collect();
        let invalid = || {
            ServerError::new(
                ErrorCode::InvalidSetting,
                "the certificate fingerprint must be 64 hexadecimal digits (SHA-256)",
            )
        };
        if digits.len() != 64 {
            return Err(invalid());
        }
        let mut bytes = [0u8; 32];
        for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| invalid())?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid())?;
        }
        Ok(Self(bytes))
    }
}

impl Serialize for CertificateFingerprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CertificateFingerprint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse()
            .map_err(|e: ServerError| serde::de::Error::custom(e.message))
    }
}

/// The provider of every TLS config of this crate (see the module docs).
pub(crate) fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CertificateFile {
    format_version: u64,
    /// The certificate's DER, hexadecimal.
    certificate: String,
    /// The PKCS#8 private key's DER, hexadecimal.
    private_key: String,
}

/// The LAN listener's certificate and key.
#[derive(Clone)]
pub(crate) struct ServerIdentity {
    certificate: CertificateDer<'static>,
    private_key: Vec<u8>,
    fingerprint: CertificateFingerprint,
}

impl fmt::Debug for ServerIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerIdentity")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl ServerIdentity {
    /// The identity stored in `dir`, if any. A file that cannot be read is
    /// [`ErrorCode::ProfileCorrupt`] and left untouched (only
    /// [`Self::replace`] overwrites it).
    pub(crate) fn load(dir: &Path) -> Result<Option<Self>, ServerError> {
        let path = dir.join(LAN_CERTIFICATE_FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(ServerError::storage("cannot read the LAN certificate", e)),
        };
        let corrupt = |detail: String| {
            ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("{} cannot be read: {detail}", path.display()),
            )
        };
        let file: CertificateFile =
            serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
        if file.format_version != FORMAT_VERSION {
            return Err(corrupt(format!(
                "unsupported format version {}",
                file.format_version
            )));
        }
        let certificate =
            decode_hex(&file.certificate).ok_or_else(|| corrupt("certificate".into()))?;
        let private_key =
            decode_hex(&file.private_key).ok_or_else(|| corrupt("private key".into()))?;
        let identity = Self::new(certificate, private_key);
        // A pair that does not belong together is as unusable as a torn file.
        identity
            .server_config(None)
            .map_err(|e| corrupt(e.message))?;
        Ok(Some(identity))
    }

    /// The stored identity, or a new one stored now.
    pub(crate) fn load_or_create(dir: &Path) -> Result<Self, ServerError> {
        match Self::load(dir)? {
            Some(identity) => Ok(identity),
            None => Self::replace(dir),
        }
    }

    /// A new certificate and key, replacing whatever `dir` held.
    pub(crate) fn replace(dir: &Path) -> Result<Self, ServerError> {
        let generated = rcgen::generate_simple_self_signed(vec![CERTIFICATE_NAME.to_owned()])
            .map_err(|e| {
                ServerError::new(
                    ErrorCode::Internal,
                    format!("cannot make a certificate: {e}"),
                )
            })?;
        let identity = Self::new(
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        );
        let body = serde_json::to_vec_pretty(&CertificateFile {
            format_version: FORMAT_VERSION,
            certificate: encode_hex(&identity.certificate),
            private_key: encode_hex(&identity.private_key),
        })
        .map_err(|e| ServerError::storage("cannot encode the LAN certificate", e))?;
        fs::create_dir_all(dir)
            .map_err(|e| ServerError::storage("cannot create the profile directory", e))?;
        write_private_atomically(
            dir,
            LAN_CERTIFICATE_TMP_FILE,
            &dir.join(LAN_CERTIFICATE_FILE),
            &body,
        )
        .map_err(|e| ServerError::storage("cannot write the LAN certificate", e))?;
        Ok(identity)
    }

    fn new(certificate: Vec<u8>, private_key: Vec<u8>) -> Self {
        let fingerprint = CertificateFingerprint::of(&certificate);
        Self {
            certificate: CertificateDer::from(certificate),
            private_key,
            fingerprint,
        }
    }

    pub(crate) fn fingerprint(&self) -> CertificateFingerprint {
        self.fingerprint
    }

    /// The TLS config of the LAN listener (TLS 1.2 and 1.3, HTTP/1.1). A
    /// client that asks for the name of `browser` gets that certificate;
    /// every other one, the native terminals included, gets this identity.
    pub(crate) fn server_config(
        &self,
        browser: Option<(String, Arc<CertifiedKey>)>,
    ) -> Result<Arc<rustls::ServerConfig>, ServerError> {
        let unusable = |e: rustls::Error| {
            ServerError::new(
                ErrorCode::Internal,
                format!("cannot use the certificate: {e}"),
            )
        };
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.private_key.clone()));
        let pinned = CertifiedKey::from_der(vec![self.certificate.clone()], key, &provider())
            .map_err(unusable)?;
        let mut config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(unusable)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(CertificateByName {
                pinned: Arc::new(pinned),
                browser,
            }));
        config.alpn_protocols = vec![ALPN_HTTP1.to_vec()];
        Ok(Arc::new(config))
    }
}

#[derive(Debug)]
struct CertificateByName {
    pinned: Arc<CertifiedKey>,
    browser: Option<(String, Arc<CertifiedKey>)>,
}

impl ResolvesServerCert for CertificateByName {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let browser = self.browser.as_ref().filter(|(host, _)| {
            hello
                .server_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(host))
        });
        Some(Arc::clone(browser.map_or(&self.pinned, |(_, key)| key)))
    }
}

/// The TLS config of a terminal that accepts only the certificate whose
/// fingerprint is `pin`.
pub(crate) fn pinned_client_config(
    pin: CertificateFingerprint,
) -> Result<Arc<rustls::ClientConfig>, ServerError> {
    client_config(Some(pin))
}

/// The TLS config of a pairing's first contact (段階 3 A2, design §5.4.3):
/// any certificate is accepted (the handshake signature is still verified)
/// and the caller records its fingerprint. No request is sent over it; every
/// request after it is pinned to the recorded fingerprint.
pub(crate) fn first_contact_client_config() -> Result<Arc<rustls::ClientConfig>, ServerError> {
    client_config(None)
}

fn client_config(
    pin: Option<CertificateFingerprint>,
) -> Result<Arc<rustls::ClientConfig>, ServerError> {
    let provider = provider();
    let verifier = Arc::new(PinnedCertificate {
        pin,
        provider: provider.clone(),
    });
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| ServerError::new(ErrorCode::Internal, format!("tls client: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN_HTTP1.to_vec()];
    Ok(Arc::new(config))
}

/// Accepts the server's certificate when its fingerprint is the pinned one,
/// whatever its name, issuer or dates: the pin is the trust (design §5.1).
/// The handshake signature is still verified, so the server must hold the
/// certificate's key. Without a pin (a pairing's first contact) every
/// certificate is accepted.
#[derive(Debug)]
struct PinnedCertificate {
    pin: Option<CertificateFingerprint>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self
            .pin
            .is_none_or(|pin| CertificateFingerprint::of(end_entity) == pin)
        {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Whether `error` (or one of its sources) is a refused server certificate:
/// the pin did not match, or the server could not prove it holds the key.
pub(crate) fn is_certificate_refusal(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(rustls::Error::InvalidCertificate(_)) = error.downcast_ref::<rustls::Error>() {
            return true;
        }
        // `io::Error::source` skips the wrapped error itself.
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            if let Some(inner) = io.get_ref() {
                if is_certificate_refusal(inner) {
                    return true;
                }
            }
        }
        current = error.source();
    }
    false
}

/// `certificate_mismatch` for the server at `base`.
pub(crate) fn certificate_mismatch(base: &impl fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::CertificateMismatch,
        format!(
            "the server at {base} presented another certificate than the configured fingerprint; nothing was sent"
        ),
    )
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    use fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(crate) fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_reads_back_from_its_display_and_plain_digits() {
        let fingerprint = CertificateFingerprint::of(b"certificate");
        let shown = fingerprint.to_string();
        assert_eq!(shown.len(), 32 * 3 - 1);
        assert_eq!(
            shown.parse::<CertificateFingerprint>().unwrap(),
            fingerprint
        );
        let plain = shown.replace(':', "").to_lowercase();
        assert_eq!(
            plain.parse::<CertificateFingerprint>().unwrap(),
            fingerprint
        );
        assert_eq!(
            "AB:CD".parse::<CertificateFingerprint>().unwrap_err().code,
            ErrorCode::InvalidSetting
        );
        let not_hex = format!("{}ZZ", &plain[..62]);
        assert!(not_hex.parse::<CertificateFingerprint>().is_err());
    }

    /// The file holding the private key is the owner's only, from its
    /// creation and after a replacement (#496 Codex).
    #[cfg(unix)]
    #[test]
    fn the_certificate_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "scada-server-tls-mode-{}",
            crate::ids::InstanceId::generate()
        ));
        let mode = || {
            fs::metadata(dir.join(LAN_CERTIFICATE_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        ServerIdentity::load_or_create(&dir).unwrap();
        assert_eq!(mode(), 0o600);
        // A temporary file a crash left with a wider mode is not reused.
        fs::write(dir.join(LAN_CERTIFICATE_TMP_FILE), b"left").unwrap();
        fs::set_permissions(
            dir.join(LAN_CERTIFICATE_TMP_FILE),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        ServerIdentity::replace(&dir).unwrap();
        assert_eq!(mode(), 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hex_round_trips() {
        let bytes = [0u8, 1, 0x7f, 0xff];
        assert_eq!(decode_hex(&encode_hex(&bytes)).unwrap(), bytes);
        assert!(decode_hex("abc").is_none());
        assert!(decode_hex("zz").is_none());
    }
}
