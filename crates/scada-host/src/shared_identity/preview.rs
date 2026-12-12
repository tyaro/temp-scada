//! Offline preparation only. Never opens credentials, writes a profile or contacts the issuer.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use scada_server::TerminalInfo;

#[derive(Serialize)]
pub struct Preview {
    json: String,
    account: String,
}

fn matches_pin(pin: &str, bytes: &[u8]) -> bool {
    let digest = Sha256::digest(bytes);
    let colon = digest
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect::<Vec<_>>()
        .join(":");
    pin.eq_ignore_ascii_case(&colon) || pin.eq_ignore_ascii_case(&format!("{digest:x}"))
}

pub fn preview(
    service: impl std::fmt::Display,
    terminals: &[TerminalInfo],
    draft: &str,
    tls_pin: &str,
    key_pin: &str,
) -> Result<Preview, ServerError> {
    if draft.len() > 128 * 1024 {
        return Err(invalid());
    }
    let entry: Enrollment = serde_json::from_str(draft).map_err(|_| invalid())?;
    let (keys, _, _) = entry.verify()?;
    // Reject trailing objects, comments and private key material even if
    // the TLS parser would skip them.
    let body = entry
        .certificate_pem
        .trim()
        .strip_prefix("-----BEGIN CERTIFICATE-----")
        .and_then(|s| s.strip_suffix("-----END CERTIFICATE-----"))
        .ok_or_else(invalid)?;
    let der = STANDARD
        .decode(body.split_ascii_whitespace().collect::<String>())
        .map_err(|_| invalid())?;
    if !matches_pin(tls_pin, &der) || !matches_pin(key_pin, &keys.current.to_bytes()) {
        return Err(invalid());
    }
    let active: HashSet<_> = terminals
        .iter()
        .filter(|t| t.revoked_at_ms.is_none())
        .map(|t| t.id)
        .collect();
    if !entry.viewer_terminals.iter().all(|id| active.contains(id)) {
        return Err(invalid());
    }
    let json = serde_json::to_string(&entry).map_err(|_| invalid())?;
    Ok(Preview {
        account: account_name(service, json.as_bytes()),
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use banto_identity::SigningKey;
    use serde_json::json;
    #[test]
    fn preview_binds_exact_bytes_and_rejects_untrusted_inputs() {
        let key = SigningKey::from_seed(&[4; 32]);
        let list = KeyList {
            iss: "a".repeat(32),
            current: key.verifying_key(),
            next: None,
        };
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .unwrap()
            .cert;
        let tls = format!("{:X}", Sha256::digest(cert.der()));
        let pin = format!("{:x}", Sha256::digest(list.current.to_bytes()));
        let id = TerminalId::generate();
        let mut terminals = [TerminalInfo {
            id,
            name: "viewer".into(),
            registered_at_ms: 0,
            revoked_at_ms: None,
            connections: 0,
        }];
        let draft = json!({"origin":"https://localhost","issuer":list.iss,"publicKey":list.current.to_hex(),"signedKeys":list.sign(&key).unwrap(),"audience":format!("scada:{}","b".repeat(32)),"certificatePem":format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",STANDARD.encode(cert.der())),"viewerTerminals":[id]});
        let input = draft.to_string();
        let result = preview("server", &terminals, &input, &tls, &pin).unwrap();
        assert_eq!(
            result.account,
            account_name("server", result.json.as_bytes())
        );
        assert_eq!(
            preview("server", &terminals, &result.json, &tls, &pin)
                .unwrap()
                .json,
            result.json
        );
        assert!(preview("server", &terminals, &input, &pin, &pin).is_err());
        assert!(preview("server", &terminals, &input, &tls, &tls).is_err());
        for (field, value) in [
            ("origin", "http://localhost"),
            ("origin", "https://localhost/path"),
            ("issuer", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            ("signedKeys", "bad"),
            ("audience", "alarm:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            ("secret", "bad"),
        ] {
            let mut bad = draft.clone();
            bad[field] = json!(value);
            assert!(preview("server", &terminals, &bad.to_string(), &tls, &pin).is_err());
        }
        assert!(preview("server", &[], &input, &tls, &pin).is_err());
        terminals[0].revoked_at_ms = Some(12);
        assert!(preview("server", &terminals, &input, &tls, &pin).is_err());
    }
}
