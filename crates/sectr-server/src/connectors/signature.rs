//! The webhook signature both sources use (Standard Webhooks, as Svix
//! sends it): `{prefix}-signature` carries space-separated
//! `v1,<base64 HMAC-SHA256>` of `"{id}.{timestamp}.{body}"`. The sources
//! differ only in the header prefix and in how the key comes from the
//! secret.

use axum::http::HeaderMap;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, Mac};
use sha2::Sha256;

/// How far a delivery's timestamp may be from now, either way.
const TIMESTAMP_TOLERANCE_SECS: i64 = 300;

/// Check a delivery's signature and timestamp: its `{prefix}-id` when they
/// hold. `now` is Unix seconds.
pub fn verify(
  headers: &HeaderMap,
  prefix: &str,
  body: &[u8],
  key: &[u8],
  now: i64,
) -> Result<String, String> {
  let header = |name: &str| {
    let name = format!("{prefix}-{name}");
    headers
      .get(&name)
      .and_then(|v| v.to_str().ok())
      .map(str::trim)
      .filter(|v| !v.is_empty())
      .ok_or_else(|| format!("missing the {name} header"))
  };
  let id = header("id")?;
  let timestamp = header("timestamp")?;
  let signatures = header("signature")?;
  let sent: i64 = timestamp
    .parse()
    .map_err(|_| format!("{prefix}-timestamp isn't Unix seconds"))?;
  if (now - sent).abs() > TIMESTAMP_TOLERANCE_SECS {
    return Err(format!("{prefix}-timestamp is too far from now"));
  }
  let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
  mac.update(format!("{id}.{timestamp}.").as_bytes());
  mac.update(body);
  let valid = signatures
    .split(' ')
    .filter_map(|part| part.strip_prefix("v1,"))
    .filter_map(|b64| BASE64.decode(b64).ok())
    .any(|sig| mac.clone().verify_slice(&sig).is_ok());
  if valid {
    Ok(id.to_owned())
  } else {
    Err("the signature doesn't match".into())
  }
}

/// Signature headers for a body, as a source would send them (tests).
#[cfg(test)]
pub fn sign(
  prefix: &str,
  id: &str,
  timestamp: i64,
  body: &[u8],
  key: &[u8],
) -> Vec<(String, String)> {
  let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
  mac.update(format!("{id}.{timestamp}.").as_bytes());
  mac.update(body);
  let sig = BASE64.encode(mac.finalize().into_bytes());
  vec![
    (format!("{prefix}-id"), id.to_owned()),
    (format!("{prefix}-timestamp"), timestamp.to_string()),
    (format!("{prefix}-signature"), format!("v1,{sig}")),
  ]
}
