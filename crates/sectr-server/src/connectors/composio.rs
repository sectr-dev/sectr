//! Composio as a connector source: its REST API for setting up a trigger
//! and the webhook it delivers to, and the checks on what it delivers.
//!
//! Composio signs deliveries the Standard Webhooks way (`webhook-*`
//! headers, see [`super::signature`]), keyed with the subscription's secret
//! as UTF-8 bytes.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The app secret holding the Composio API key the connectors use.
pub const API_KEY_SECRET: &str = "COMPOSIO_API_KEY";

/// The only Composio event that starts sessions.
const TRIGGER_MESSAGE: &str = "composio.trigger.message";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// A Composio API client for one project (one API key).
pub struct Client {
  http: reqwest::Client,
  base: String,
  key: String,
}

#[derive(Deserialize)]
struct Subscription {
  id: String,
  webhook_url: String,
  secret: String,
}

#[derive(Deserialize)]
struct Subscriptions {
  items: Vec<Subscription>,
}

#[derive(Serialize)]
struct NewSubscription<'a> {
  webhook_url: &'a str,
  enabled_events: [&'static str; 1],
  version: &'static str,
}

#[derive(Serialize)]
struct TriggerUpsert<'a> {
  user_id: &'a str,
  trigger_config: &'a Map<String, Value>,
}

#[derive(Serialize)]
struct TriggerStatus {
  status: &'static str,
}

#[derive(Deserialize)]
struct Upserted {
  trigger_id: String,
}

impl Client {
  pub fn new(base: &str, key: &str) -> Self {
    Client {
      http: reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .expect("a reqwest client builds"),
      base: base.trim_end_matches('/').to_owned(),
      key: key.to_owned(),
    }
  }

  async fn call<B: Serialize>(
    &self,
    method: reqwest::Method,
    path: &str,
    body: Option<&B>,
  ) -> Result<Value, String> {
    let mut request = self
      .http
      .request(method, format!("{}{path}", self.base))
      .header("x-api-key", &self.key);
    if let Some(body) = body {
      request = request.json(body);
    }
    let response = request
      .send()
      .await
      .map_err(|e| format!("couldn't reach Composio: {e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
      let mut text = text.trim().to_owned();
      text.truncate(300);
      return Err(format!("Composio answered {status}: {text}"));
    }
    if text.trim().is_empty() {
      return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("Composio's answer isn't JSON: {e}"))
  }

  /// The project's webhook subscription to `url`, created if there's none:
  /// `(subscription id, signing secret)`. A subscription to another URL is
  /// left alone; if Composio refuses a second one, the error names it.
  pub async fn ensure_subscription(&self, url: &str) -> Result<(String, String), String> {
    let listed: Subscriptions = serde_json::from_value(
      self
        .call(
          reqwest::Method::GET,
          "/api/v3.1/webhook_subscriptions",
          None::<&()>,
        )
        .await?,
    )
    .map_err(|e| format!("unexpected webhook subscriptions from Composio: {e}"))?;
    if let Some(ours) = listed.items.iter().find(|s| s.webhook_url == url) {
      return Ok((ours.id.clone(), ours.secret.clone()));
    }
    let created = self
      .call(
        reqwest::Method::POST,
        "/api/v3.1/webhook_subscriptions",
        Some(&NewSubscription {
          webhook_url: url,
          enabled_events: [TRIGGER_MESSAGE],
          version: "V3",
        }),
      )
      .await;
    match created {
      Ok(value) => {
        let created: Subscription = serde_json::from_value(value)
          .map_err(|e| format!("unexpected webhook subscription from Composio: {e}"))?;
        Ok((created.id, created.secret))
      }
      Err(e) if !listed.items.is_empty() => {
        let others: Vec<&str> = listed
          .items
          .iter()
          .map(|s| s.webhook_url.as_str())
          .collect();
        Err(format!(
          "the Composio project already sends its webhooks to {}, and Sectr couldn't add its own ({e})",
          others.join(", ")
        ))
      }
      Err(e) => Err(e),
    }
  }

  /// Create or update the trigger instance for `slug` on `user_id`'s
  /// connected account: its id.
  pub async fn upsert_trigger(
    &self,
    slug: &str,
    user_id: &str,
    config: &Map<String, Value>,
  ) -> Result<String, String> {
    let upserted: Upserted = serde_json::from_value(
      self
        .call(
          reqwest::Method::POST,
          &format!("/api/v3.1/trigger_instances/{slug}/upsert"),
          Some(&TriggerUpsert {
            user_id,
            trigger_config: config,
          }),
        )
        .await?,
    )
    .map_err(|e| format!("unexpected trigger from Composio: {e}"))?;
    Ok(upserted.trigger_id)
  }

  /// Turn a trigger instance off (a connector removed from sectr.toml).
  pub async fn disable_trigger(&self, trigger_id: &str) -> Result<(), String> {
    self
      .call(
        reqwest::Method::PATCH,
        &format!("/api/v3.1/trigger_instances/manage/{trigger_id}"),
        Some(&TriggerStatus { status: "disable" }),
      )
      .await
      .map(|_| ())
  }
}

/// Check a delivery's signature and timestamp: the delivery id
/// (`webhook-id`) when they hold. `now` is Unix seconds.
pub fn verify(
  headers: &axum::http::HeaderMap,
  body: &[u8],
  secret: &str,
  now: i64,
) -> Result<String, String> {
  super::signature::verify(headers, "webhook", body, secret.as_bytes(), now)
}

/// A delivered trigger event.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggerEvent {
  pub trigger_id: String,
  pub trigger_slug: String,
  /// The trigger's own payload (Composio's `data`).
  pub data: Value,
}

/// The trigger event a delivery carries, or `None` for Composio's other
/// events (connection notices and the like).
pub fn parse_event(body: &[u8]) -> Result<Option<TriggerEvent>, String> {
  let value: Value =
    serde_json::from_slice(body).map_err(|e| format!("the body isn't JSON: {e}"))?;
  if value.get("type").and_then(Value::as_str) != Some(TRIGGER_MESSAGE) {
    return Ok(None);
  }
  let metadata = value
    .get("metadata")
    .ok_or("a trigger event without metadata")?;
  let field = |name: &str| {
    metadata
      .get(name)
      .and_then(Value::as_str)
      .map(str::to_owned)
      .ok_or_else(|| format!("a trigger event without metadata.{name}"))
  };
  Ok(Some(TriggerEvent {
    trigger_id: field("trigger_id")?,
    trigger_slug: field("trigger_slug")?,
    data: value.get("data").cloned().unwrap_or(Value::Null),
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use axum::http::HeaderMap;
  use serde_json::json;

  fn headers(id: &str, ts: &str, sig: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("webhook-id", id.parse().unwrap());
    h.insert("webhook-timestamp", ts.parse().unwrap());
    h.insert("webhook-signature", sig.parse().unwrap());
    h
  }

  // Computed with Composio's Python SDK (composio 0.37,
  // `verify_webhook_signature`'s algorithm): secret "test-secret", id
  // "msg_1", timestamp 1766400000, body `{"a":1}`.
  const SIG: &str = "v1,kKDK5+KZHR4XERmhZ1n+P5QsoO/45QbFx508uQRcP3o=";

  #[test]
  fn a_signed_delivery_verifies() {
    let h = headers("msg_1", "1766400000", SIG);
    assert_eq!(
      verify(&h, br#"{"a":1}"#, "test-secret", 1766400010).unwrap(),
      "msg_1"
    );
    // Among other signatures (a rotated secret's) too.
    let h = headers("msg_1", "1766400000", &format!("v1,AAAA {SIG}"));
    assert!(verify(&h, br#"{"a":1}"#, "test-secret", 1766400010).is_ok());
  }

  #[test]
  fn tampering_or_staleness_fails() {
    let h = headers("msg_1", "1766400000", SIG);
    assert!(verify(&h, br#"{"a":2}"#, "test-secret", 1766400010).is_err());
    assert!(verify(&h, br#"{"a":1}"#, "other-secret", 1766400010).is_err());
    assert!(verify(&h, br#"{"a":1}"#, "test-secret", 1766400000 + 301).is_err());
    let h = headers("msg_2", "1766400000", SIG);
    assert!(
      verify(&h, br#"{"a":1}"#, "test-secret", 1766400010).is_err(),
      "the id is signed"
    );
    assert!(verify(&HeaderMap::new(), br#"{"a":1}"#, "test-secret", 0).is_err());
  }

  #[test]
  fn only_trigger_messages_are_events() {
    let body = json!({
      "id": "msg_1", "timestamp": "2026-12-22T00:00:00Z", "type": "composio.trigger.message",
      "metadata": {"trigger_id": "ti_1", "trigger_slug": "GITHUB_ISSUE_ADDED_EVENT", "log_id": "l",
                   "connected_account_id": "ca", "auth_config_id": "ac", "user_id": "u"},
      "data": {"number": 7}
    });
    let event = parse_event(body.to_string().as_bytes()).unwrap().unwrap();
    assert_eq!(event.trigger_id, "ti_1");
    assert_eq!(event.data, json!({"number": 7}));
    let notice =
      json!({"id": "m", "type": "composio.connected_account.expired", "metadata": {}, "data": {}});
    assert_eq!(parse_event(notice.to_string().as_bytes()).unwrap(), None);
    assert!(parse_event(b"not json").is_err());
  }
}
