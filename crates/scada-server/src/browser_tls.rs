//! The certificate a browser terminal checks (design
//! `docs/design/runtime/scada-server-terminal-connection.md` §6).
//!
//! A browser cannot pin a fingerprint, so the server keeps a small CA of its
//! own ([`BROWSER_CA_FILE`]) whose certificate is installed once on each
//! browser's computer. Its certificate is limited to this server's name
//! (`scada-<last 8 of serviceId>.local`): the name constraints leave out every
//! other DNS name and every IP address, the extended key usage every use but a
//! TLS server. Whether a browser applies the constraints of a root it trusts
//! directly depends on the browser and its trust store (RFC 5280 §6.1 leaves
//! the trust anchor out of the path), so the key must be guarded as if they
//! did not hold until the acceptance test of the design has shown it.
//!
//! The certificate served under that name is made in memory and signed by the
//! CA. It is renewed without a new installation and its key is never stored.
//! The native terminals connect by address and keep seeing the self-signed
//! certificate they pin (`tls.rs`): the name in the TLS hello selects.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::error::{ErrorCode, ServerError};
use crate::profile::write_private_atomically;
use crate::tls::{decode_hex, encode_hex, provider, CertificateFingerprint};

/// File of the browser CA's certificate and private key inside the profile
/// directory.
pub const BROWSER_CA_FILE: &str = "browser-ca.json";
const BROWSER_CA_TMP_FILE: &str = "browser-ca.json.tmp";
const FORMAT_VERSION: u64 = 1;
/// Replacing the CA means visiting every browser's computer again.
const CA_DAYS: i64 = 3650;
const LEAF_DAYS: i64 = 397;
/// A leaf with less than this left is replaced at the next connection.
const RENEW_BEFORE_DAYS: i64 = 30;
/// Room for a browser whose clock is behind the server's.
const BACKDATE_DAYS: i64 = 1;

/// What a browser's computer needs to trust this server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserAccess {
    /// The only name the certificate is valid for.
    pub host: String,
    /// The CA certificate to install (DER). Public; the key stays in the profile.
    pub ca_certificate: Vec<u8>,
    /// Compared by the operator when installing.
    pub ca_fingerprint: CertificateFingerprint,
    /// Seconds since the Unix epoch. The CA must be replaced by then.
    pub ca_not_after: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CaFile {
    format_version: u64,
    host: String,
    /// Seconds since the Unix epoch, as in the certificate.
    not_after: i64,
    /// DER, hexadecimal.
    certificate: String,
    /// PKCS#8 DER, hexadecimal.
    private_key: String,
}

pub(crate) struct BrowserCa {
    host: String,
    certificate: Vec<u8>,
    key: KeyPair,
    not_after: OffsetDateTime,
}

impl fmt::Debug for BrowserCa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserCa")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// The certificate served to browsers, and when to make the next one.
#[derive(Debug)]
pub(crate) struct BrowserLeaf {
    pub(crate) key: Arc<CertifiedKey>,
    not_before: OffsetDateTime,
    renew_at: OffsetDateTime,
}

impl BrowserLeaf {
    /// Also false when the clock was set back to before the certificate.
    pub(crate) fn is_fresh(&self, now: OffsetDateTime) -> bool {
        self.not_before <= now && now < self.renew_at
    }
}

fn internal(what: &str, error: impl fmt::Display) -> ServerError {
    ServerError::new(ErrorCode::Internal, format!("{what}: {error}"))
}

/// The issuer's fields; the certificate itself is stored, never remade.
fn ca_params(host: &str, now: OffsetDateTime) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, format!("Banto SCADA CA {host}"));
    params.not_before = now - Duration::days(BACKDATE_DAYS);
    params.not_after = now + Duration::days(CA_DAYS);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    // A DNS constraint also covers the names below it (RFC 5280 §4.2.1.10)
    // and has no portable way to leave them out.
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::DnsName(host.to_owned())],
        // A kind of name that is not mentioned is not constrained.
        excluded_subtrees: vec![
            GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(
                Ipv4Addr::UNSPECIFIED.into(),
                0,
            )),
            GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(
                Ipv6Addr::UNSPECIFIED.into(),
                0,
            )),
        ],
    });
    params
}

impl BrowserCa {
    /// The CA stored in `dir`, if any. One that cannot be read, or that was
    /// made for another name, is [`ErrorCode::ProfileCorrupt`] and left
    /// untouched (only [`Self::replace`] overwrites it).
    pub(crate) fn load(dir: &Path, host: &str) -> Result<Option<Self>, ServerError> {
        let path = dir.join(BROWSER_CA_FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(ServerError::storage("cannot read the browser CA", e)),
        };
        // Never the parser's text: it could quote the file, which holds the key.
        let corrupt = |detail: &str| {
            ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("{} cannot be read: {detail}", path.display()),
            )
        };
        let file: CaFile = serde_json::from_slice(&bytes).map_err(|_| corrupt("format"))?;
        if file.format_version != FORMAT_VERSION {
            return Err(corrupt("unsupported format version"));
        }
        if file.host != host {
            return Err(corrupt("made for another server"));
        }
        let certificate = decode_hex(&file.certificate).ok_or_else(|| corrupt("certificate"))?;
        let private_key = decode_hex(&file.private_key).ok_or_else(|| corrupt("private key"))?;
        // Also refuses a key that is not the certificate's.
        certified(vec![certificate.clone()], private_key.clone())
            .map_err(|_| corrupt("the certificate and the key do not belong together"))?;
        let key = KeyPair::try_from(private_key).map_err(|_| corrupt("private key"))?;
        let not_after = OffsetDateTime::from_unix_timestamp(file.not_after)
            .map_err(|_| corrupt("expiry date"))?;
        Ok(Some(Self {
            host: file.host,
            certificate,
            key,
            not_after,
        }))
    }

    pub(crate) fn load_or_create(
        dir: &Path,
        host: &str,
        now: OffsetDateTime,
    ) -> Result<Self, ServerError> {
        match Self::load(dir, host)? {
            Some(ca) => Ok(ca),
            None => Self::replace(dir, host, now),
        }
    }

    /// A new CA, replacing whatever `dir` held.
    pub(crate) fn replace(
        dir: &Path,
        host: &str,
        now: OffsetDateTime,
    ) -> Result<Self, ServerError> {
        let key = KeyPair::generate().map_err(|e| internal("cannot make the browser CA key", e))?;
        let params = ca_params(host, now);
        let certificate = params
            .self_signed(&key)
            .map_err(|e| internal("cannot make the browser CA", e))?
            .der()
            .to_vec();
        // Certificates hold whole seconds.
        let not_after = params.not_after.unix_timestamp();
        let body = serde_json::to_vec_pretty(&CaFile {
            format_version: FORMAT_VERSION,
            host: host.to_owned(),
            not_after,
            certificate: encode_hex(&certificate),
            private_key: encode_hex(key.serialized_der()),
        })
        .map_err(|e| ServerError::storage("cannot encode the browser CA", e))?;
        fs::create_dir_all(dir)
            .map_err(|e| ServerError::storage("cannot create the profile directory", e))?;
        write_private_atomically(dir, BROWSER_CA_TMP_FILE, &dir.join(BROWSER_CA_FILE), &body)
            .map_err(|e| ServerError::storage("cannot write the browser CA", e))?;
        Ok(Self {
            host: host.to_owned(),
            certificate,
            key,
            not_after: OffsetDateTime::from_unix_timestamp(not_after)
                .map_err(|e| internal("cannot make the browser CA", e))?,
        })
    }

    pub(crate) fn access(&self) -> BrowserAccess {
        BrowserAccess {
            host: self.host.clone(),
            ca_certificate: self.certificate.clone(),
            ca_fingerprint: CertificateFingerprint::of(&self.certificate),
            ca_not_after: self.not_after.unix_timestamp(),
        }
    }

    /// A new certificate for the server's name, never outliving the CA.
    pub(crate) fn issue(&self, now: OffsetDateTime) -> Result<BrowserLeaf, ServerError> {
        self.issue_for(&self.host, now)
    }

    fn issue_for(&self, name: &str, now: OffsetDateTime) -> Result<BrowserLeaf, ServerError> {
        if self.not_after <= now {
            return Err(ServerError::new(
                ErrorCode::ProfileCorrupt,
                "the browser CA has expired; make a new one and install it on the browsers",
            ));
        }
        let full = now + Duration::days(LEAF_DAYS);
        let not_after = full.min(self.not_after);
        let key = sign_leaf(
            &ca_params(&self.host, now),
            &self.key,
            &[name.to_owned()],
            now,
            not_after,
        )?;
        let renew_at = if not_after < full {
            // Cut short by the CA: an earlier renewal would gain nothing.
            not_after
        } else {
            full - Duration::days(RENEW_BEFORE_DAYS)
        };
        Ok(BrowserLeaf {
            key,
            not_before: now - Duration::days(BACKDATE_DAYS),
            renew_at,
        })
    }
}

/// A server certificate for `names` (the first is its subject), signed by the CA of `ca` and `ca_key`.
fn sign_leaf(
    ca: &CertificateParams,
    ca_key: &KeyPair,
    names: &[String],
    now: OffsetDateTime,
    not_after: OffsetDateTime,
) -> Result<Arc<CertifiedKey>, ServerError> {
    let failed = |e: rcgen::Error| internal("cannot make the browser certificate", e);
    let mut params = CertificateParams::new(names).map_err(failed)?;
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, names[0].as_str());
    params.not_before = now - Duration::days(BACKDATE_DAYS);
    params.not_after = not_after;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    let key = KeyPair::generate().map_err(failed)?;
    let leaf = params
        .signed_by(&key, &Issuer::from_params(ca, ca_key))
        .map_err(failed)?;
    certified(vec![leaf.der().to_vec()], key.serialize_der())
}

fn certified(chain: Vec<Vec<u8>>, key: Vec<u8>) -> Result<Arc<CertifiedKey>, ServerError> {
    let chain = chain.into_iter().map(CertificateDer::from).collect();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key));
    CertifiedKey::from_der(chain, key, &provider())
        .map(Arc::new)
        .map_err(|e| internal("cannot use the browser certificate", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::client::WebPkiServerVerifier;
    use rustls::pki_types::{ServerName, UnixTime};
    use rustls::RootCertStore;

    const HOST: &str = "scada-0a1b2c3d.local";

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("scada-browser-ca-{}", uuid::Uuid::now_v7()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn verify(ca: &BrowserCa, leaf: &BrowserLeaf, name: &str, at: OffsetDateTime) -> bool {
        trusts(&ca.certificate, &leaf.key, name, at)
    }

    fn trusts(ca: &[u8], leaf: &CertifiedKey, name: &str, at: OffsetDateTime) -> bool {
        let mut roots = RootCertStore::empty();
        roots.add(ca.to_vec().into()).unwrap();
        let at = std::time::Duration::from_secs(at.unix_timestamp() as u64);
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .unwrap()
            .verify_server_cert(
                &leaf.cert[0],
                &[],
                &ServerName::try_from(name.to_owned()).unwrap(),
                &[],
                UnixTime::since_unix_epoch(at),
            )
            .is_ok()
    }

    #[test]
    fn the_ca_can_only_speak_for_its_own_server() {
        let dir = Dir::new();
        let now = OffsetDateTime::now_utc();
        let ca = BrowserCa::replace(&dir.0, HOST, now).unwrap();
        assert!(verify(&ca, &ca.issue(now).unwrap(), HOST, now));
        for other in [
            "scada-ffffffff.local",
            "example.com",
            "192.0.2.1",
            "2001:db8::1",
        ] {
            let forged = ca.issue_for(other, now).unwrap();
            assert!(!verify(&ca, &forged, other, now), "{other}");
        }
        // Known and accepted: the names below its own are covered too.
        let below = format!("child.{HOST}");
        assert!(verify(
            &ca,
            &ca.issue_for(&below, now).unwrap(),
            &below,
            now
        ));
        let another = Dir::new();
        let another = BrowserCa::replace(&another.0, HOST, now).unwrap();
        assert!(!verify(&another, &ca.issue(now).unwrap(), HOST, now));
    }

    #[test]
    fn a_reloaded_ca_renews_the_certificate_until_it_expires() {
        let dir = Dir::new();
        let now = OffsetDateTime::now_utc();
        let made = BrowserCa::replace(&dir.0, HOST, now).unwrap();
        let ca = BrowserCa::load(&dir.0, HOST).unwrap().unwrap();
        assert_eq!(ca.access(), made.access());

        let leaf = ca.issue(now).unwrap();
        assert!(leaf.is_fresh(now));
        assert!(!leaf.is_fresh(now - Duration::days(2)));
        let late = now + Duration::days(LEAF_DAYS - RENEW_BEFORE_DAYS);
        assert!(!leaf.is_fresh(late));
        assert!(verify(&ca, &leaf, HOST, late));
        assert!(verify(&ca, &ca.issue(late).unwrap(), HOST, late));

        let last_days = now + Duration::days(CA_DAYS - 10);
        let short = ca.issue(last_days).unwrap();
        assert!(short.is_fresh(last_days));
        assert!(verify(&ca, &short, HOST, last_days));
        let end = now + Duration::days(CA_DAYS + 1);
        assert!(!short.is_fresh(end));
        assert!(ca.issue(end).is_err());
    }

    #[test]
    fn an_unusable_file_is_refused_and_kept() {
        let dir = Dir::new();
        let now = OffsetDateTime::now_utc();
        assert!(BrowserCa::load(&dir.0, HOST).unwrap().is_none());
        BrowserCa::replace(&dir.0, HOST, now).unwrap();
        let path = dir.0.join(BROWSER_CA_FILE);
        let good = fs::read_to_string(&path).unwrap();
        let error = BrowserCa::load(&dir.0, "scada-ffffffff.local").unwrap_err();
        assert_eq!(error.code, ErrorCode::ProfileCorrupt);

        let other = Dir::new();
        BrowserCa::replace(&other.0, HOST, now).unwrap();
        let mut mixed: serde_json::Value = serde_json::from_str(&good).unwrap();
        let donor: serde_json::Value =
            serde_json::from_slice(&fs::read(other.0.join(BROWSER_CA_FILE)).unwrap()).unwrap();
        mixed["privateKey"] = donor["privateKey"].clone();
        for bad in ["{".to_owned(), mixed.to_string()] {
            fs::write(&path, &bad).unwrap();
            let error = BrowserCa::load_or_create(&dir.0, HOST, now).unwrap_err();
            assert_eq!(error.code, ErrorCode::ProfileCorrupt);
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }

    /// Two test CAs for the acceptance of the name constraints in a real
    /// browser (`docs/project/browser-terminal-acceptance.md` §3): one as the
    /// server makes it, and a control without the constraints. A browser that
    /// takes a name from the control and not from the first refuses it for the
    /// constraints and nothing else. Short-lived; the keys are never written.
    struct Kit {
        host: String,
        cas: Vec<KitCa>,
        /// The name to open, and the names in its certificate. The last site
        /// is opened by the server's own name and refused for the IPv6
        /// address beside it, so the test needs no IPv6 network.
        sites: [(String, Vec<String>); 4],
    }

    struct KitCa {
        label: &'static str,
        certificate: Vec<u8>,
        /// For each of `sites`.
        leaves: Vec<Arc<CertifiedKey>>,
    }

    const KIT_DAYS: i64 = 3;

    fn kit(ip: &str, now: OffsetDateTime) -> Kit {
        let id = uuid::Uuid::now_v7().simple().to_string();
        let host = format!("scada-{}.local", &id[24..]);
        let other = "other.scada-kit.test".to_owned();
        let sites = [
            (host.clone(), vec![host.clone()]),
            (other.clone(), vec![other]),
            (ip.to_owned(), vec![ip.to_owned()]),
            (host.clone(), vec![host.clone(), "2001:db8::1".into()]),
        ];
        let not_after = now + Duration::days(KIT_DAYS);
        let cas = ["limited", "control"].map(|label| {
            let mut ca = ca_params(&host, now);
            ca.not_after = not_after;
            ca.distinguished_name = DistinguishedName::new();
            ca.distinguished_name.push(
                DnType::CommonName,
                format!("Banto SCADA ACCEPTANCE TEST ({label}) {host}"),
            );
            if label == "control" {
                ca.name_constraints = None;
            }
            let key = KeyPair::generate().unwrap();
            let certificate = ca.self_signed(&key).unwrap().der().to_vec();
            let leaves = sites
                .iter()
                .map(|(_, names)| sign_leaf(&ca, &key, names, now, not_after).unwrap())
                .collect();
            KitCa {
                label,
                certificate,
                leaves,
            }
        });
        Kit {
            host,
            cas: cas.into(),
            sites,
        }
    }

    #[test]
    fn the_acceptance_kit_differs_by_the_constraints_only() {
        let now = OffsetDateTime::now_utc();
        let kit = kit("192.0.2.1", now);
        for KitCa {
            label,
            certificate: ca,
            leaves,
        } in &kit.cas
        {
            for (site, (name, leaf)) in kit
                .sites
                .iter()
                .map(|(name, _)| name)
                .zip(leaves)
                .enumerate()
            {
                let expected = *label == "control" || site == 0;
                assert_eq!(trusts(ca, leaf, name, now), expected, "{label} {site}");
            }
        }
    }

    /// Serves the kit until stopped (Ctrl+C) and writes the two CA
    /// certificates to `SCADA_KIT_DIR`. `SCADA_KIT_IP` is this computer's IPv4
    /// address the browser's computer reaches.
    #[tokio::test]
    #[ignore = "serves the browser acceptance kit until stopped"]
    async fn serve_the_acceptance_kit() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = std::path::PathBuf::from(std::env::var("SCADA_KIT_DIR").expect("SCADA_KIT_DIR"));
        let ip: Ipv4Addr = std::env::var("SCADA_KIT_IP")
            .expect("SCADA_KIT_IP")
            .parse()
            .expect("an IPv4 address");
        let kit = kit(&ip.to_string(), OffsetDateTime::now_utc());
        fs::create_dir_all(&dir).unwrap();
        println!("hosts: {ip} {} {}", kit.host, kit.sites[1].0);
        let mut port = 9441;
        for KitCa {
            label,
            certificate: ca,
            leaves,
        } in &kit.cas
        {
            let file = dir.join(format!("scada-kit-{label}.cer"));
            fs::write(&file, ca).unwrap();
            println!(
                "{label}: {} {}",
                file.display(),
                encode_hex(&<sha2::Sha256 as sha2::Digest>::digest(ca),).to_uppercase()
            );
            for (site, ((name, _), leaf)) in kit.sites.iter().zip(leaves).enumerate() {
                let mut config = rustls::ServerConfig::builder_with_provider(provider())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(
                        Arc::clone(leaf),
                    )));
                config.alpn_protocols = vec![b"http/1.1".to_vec()];
                let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config));
                let listener = tokio::net::TcpListener::bind((ip, port)).await.unwrap();
                println!("  {} https://{name}:{port}/", site + 1);
                let body = format!("SCADA KIT {label} {}", site + 1);
                tokio::spawn(async move {
                    loop {
                        let Ok((stream, _)) = listener.accept().await else {
                            continue;
                        };
                        let (tls, body) = (tls.clone(), body.clone());
                        tokio::spawn(async move {
                            let Ok(mut stream) = tls.accept(stream).await else {
                                return;
                            };
                            let mut request = [0u8; 4096];
                            let _ = stream.read(&mut request).await;
                            let answer = format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(answer.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                });
                port += 1;
            }
        }
        println!("Ctrl+C to stop; the keys are gone with it");
        std::future::pending::<()>().await;
    }
}
