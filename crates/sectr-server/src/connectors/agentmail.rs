//! AgentMail as a connector source: mail arriving at an inbox starts a
//! session. Sectr keeps one AgentMail webhook per app, subscribed to
//! `message.received` for the inboxes the app's connectors name.
//!
//! AgentMail delivers through Svix: `svix-*` headers (see
//! [`super::signature`]), keyed with the base64 after the secret's
//! `whsec_`. Redeliveries share the payload's `event_id`.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The app secret holding the AgentMail API key the connectors use.
pub const API_KEY_SECRET: &str = "AGENTMAIL_API_KEY";

/// The only AgentMail event that starts sessions.
const MESSAGE_RECEIVED: &str = "message.received";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// An AgentMail API client for one API key.
pub struct Client {
  http: reqwest::Client,
  base: String,
  key: String,
}

#[derive(Deserialize)]
struct Webhook {
  webhook_id: String,
  url: String,
  #[serde(default)]
  inbox_ids: Vec<String>,
}

#[derive(Deserialize)]
struct Webhooks {
  webhooks: Vec<Webhook>,
  #[serde(default)]
  next_page_token: Option<String>,
}

#[derive(Serialize)]
struct NewWebhook<'a> {
  url: &'a str,
  event_types: [&'static str; 1],
  inbox_ids: &'a [String],
}

#[derive(Serialize)]
struct WebhookUpdate<'a> {
  event_types: [&'static str; 1],
  enabled: bool,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  add_inbox_ids: Vec<&'a String>,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  remove_inbox_ids: Vec<&'a String>,
}

#[derive(Deserialize)]
struct WithSecret {
  webhook_id: String,
  secret: String,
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
      .bearer_auth(&self.key);
    if let Some(body) = body {
      request = request.json(body);
    }
    let response = request
      .send()
      .await
      .map_err(|e| format!("couldn't reach AgentMail: {e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
      let mut text = text.trim().to_owned();
      text.truncate(300);
      return Err(format!("AgentMail answered {status}: {text}"));
    }
    if text.trim().is_empty() {
      return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("AgentMail's answer isn't JSON: {e}"))
  }

  async fn find_webhook(&self, url: &str) -> Result<Option<Webhook>, String> {
    let mut page: Option<String> = None;
    for _ in 0..20 {
      let path = match &page {
        Some(token) => format!("/v0/webhooks?limit=100&page_token={}", urlencode(token)),
        None => "/v0/webhooks?limit=100".to_owned(),
      };
      let listed: Webhooks =
        serde_json::from_value(self.call(reqwest::Method::GET, &path, None::<&()>).await?)
          .map_err(|e| format!("unexpected webhooks from AgentMail: {e}"))?;
      if let Some(ours) = listed.webhooks.into_iter().find(|w| w.url == url) {
        return Ok(Some(ours));
      }
      match listed.next_page_token {
        Some(token) if !token.is_empty() => page = Some(token),
        _ => return Ok(None),
      }
    }
    Ok(None)
  }

  /// The webhook to `url` for `inboxes`' new mail, created or brought up
  /// to date: `(webhook id, signing secret)`.
  pub async fn ensure_webhook(
    &self,
    url: &str,
    inboxes: &[String],
  ) -> Result<(String, String), String> {
    let answer = match self.find_webhook(url).await? {
      Some(existing) => {
        let update = WebhookUpdate {
          event_types: [MESSAGE_RECEIVED],
          enabled: true,
          add_inbox_ids: inboxes
            .iter()
            .filter(|i| !existing.inbox_ids.contains(i))
            .collect(),
          remove_inbox_ids: existing
            .inbox_ids
            .iter()
            .filter(|i| !inboxes.contains(i))
            .collect(),
        };
        self
          .call(
            reqwest::Method::PATCH,
            &format!("/v0/webhooks/{}", existing.webhook_id),
            Some(&update),
          )
          .await?
      }
      None => {
        self
          .call(
            reqwest::Method::POST,
            "/v0/webhooks",
            Some(&NewWebhook {
              url,
              event_types: [MESSAGE_RECEIVED],
              inbox_ids: inboxes,
            }),
          )
          .await?
      }
    };
    let hook: WithSecret = serde_json::from_value(answer)
      .map_err(|e| format!("unexpected webhook from AgentMail: {e}"))?;
    Ok((hook.webhook_id, hook.secret))
  }

  /// Remove the app's webhook (its last AgentMail connector is gone).
  pub async fn delete_webhook(&self, webhook_id: &str) -> Result<(), String> {
    self
      .call(
        reqwest::Method::DELETE,
        &format!("/v0/webhooks/{webhook_id}"),
        None::<&()>,
      )
      .await
      .map(|_| ())
  }
}

fn urlencode(s: &str) -> String {
  s.bytes()
    .map(|b| match b {
      b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
        (b as char).to_string()
      }
      _ => format!("%{b:02X}"),
    })
    .collect()
}

/// Check a delivery's signature and timestamp (`now`, Unix seconds).
pub fn verify(
  headers: &axum::http::HeaderMap,
  body: &[u8],
  secret: &str,
  now: i64,
) -> Result<(), String> {
  let key = BASE64
    .decode(secret.strip_prefix("whsec_").unwrap_or(secret))
    .map_err(|_| "the stored AgentMail secret isn't whsec_<base64>".to_owned())?;
  super::signature::verify(headers, "svix", body, &key, now).map(|_| ())
}

/// A delivered `message.received`.
#[derive(Debug, Clone, PartialEq)]
pub struct MailEvent {
  /// The same on every redelivery.
  pub event_id: String,
  pub inbox_id: String,
  /// AgentMail's `message` object.
  pub message: Value,
}

/// The new mail a delivery carries, or `None` for AgentMail's other events.
pub fn parse_event(body: &[u8]) -> Result<Option<MailEvent>, String> {
  let value: Value =
    serde_json::from_slice(body).map_err(|e| format!("the body isn't JSON: {e}"))?;
  if value.get("event_type").and_then(Value::as_str) != Some(MESSAGE_RECEIVED) {
    return Ok(None);
  }
  let event_id = value
    .get("event_id")
    .and_then(Value::as_str)
    .ok_or("an event without event_id")?;
  let message = value
    .get("message")
    .cloned()
    .ok_or("a message.received without message")?;
  let inbox_id = message
    .get("inbox_id")
    .and_then(Value::as_str)
    .ok_or("a message without inbox_id")?
    .to_owned();
  Ok(Some(MailEvent {
    event_id: event_id.to_owned(),
    inbox_id,
    message,
  }))
}

/// Whether the message's sender is one of `senders` (addresses, any case).
/// No senders: anyone.
pub fn sender_allowed(message: &Value, senders: &[String]) -> bool {
  if senders.is_empty() {
    return true;
  }
  let from = message
    .get("from")
    .and_then(Value::as_str)
    .unwrap_or_default();
  let address = match (from.rfind('<'), from.rfind('>')) {
    (Some(open), Some(close)) if open < close => &from[open + 1..close],
    _ => from,
  }
  .trim();
  senders.iter().any(|s| s.eq_ignore_ascii_case(address))
}

/// A message as a session reads it: its headers, then its body as text
/// (from the HTML part when there is one: it often holds more than the
/// plain-text part).
pub fn email_text(message: &Value) -> String {
  let field = |name: &str| {
    message
      .get(name)
      .and_then(Value::as_str)
      .unwrap_or_default()
  };
  let to = match message.get("to") {
    Some(Value::Array(list)) => list
      .iter()
      .filter_map(Value::as_str)
      .collect::<Vec<_>>()
      .join(", "),
    Some(Value::String(s)) => s.clone(),
    _ => String::new(),
  };
  let body = match field("html") {
    "" => match field("text") {
      "" => field("preview").to_owned(),
      text => text.to_owned(),
    },
    html => html_to_text(html),
  };
  format!(
    "From: {}\nTo: {to}\nSubject: {}\n\n{}",
    field("from"),
    field("subject"),
    body.trim()
  )
}

/// Enough HTML-to-text for mail: a link keeps its text and its target as
/// `text (href)`, block ends become line breaks, and `<head>`, `<style>`
/// and `<script>` go.
pub fn html_to_text(html: &str) -> String {
  let lower = html.to_ascii_lowercase();
  let mut out = String::with_capacity(html.len() / 2);
  let mut href: Option<String> = None;
  let mut i = 0;
  while i < html.len() {
    let Some(open) = html[i..].find('<').map(|o| i + o) else {
      out.push_str(&decode_entities(&html[i..]));
      break;
    };
    out.push_str(&decode_entities(&html[i..open]));
    let Some(close) = html[open..].find('>').map(|c| open + c) else {
      break;
    };
    let tag = &lower[open + 1..close];
    let name: String = tag
      .trim_start_matches('/')
      .chars()
      .take_while(|c| c.is_ascii_alphanumeric())
      .collect();
    let closing = tag.starts_with('/');
    i = close + 1;
    match (closing, name.as_str()) {
      (false, "head" | "style" | "script") => {
        let end = format!("</{name}");
        i = lower[i..]
          .find(&end)
          .and_then(|e| lower[i + e..].find('>').map(|c| i + e + c + 1))
          .unwrap_or(html.len());
      }
      (false, "a") => href = attribute(&html[open + 1..close], "href"),
      (true, "a") => {
        if let Some(target) = href.take().filter(|h| !h.is_empty()) {
          out.push_str(&format!(" ({})", decode_entities(&target)));
        }
      }
      (false, "br") => out.push('\n'),
      (true, "p" | "div" | "tr" | "li" | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
        out.push('\n')
      }
      _ => {}
    }
  }
  let lines: Vec<String> = out
    .lines()
    .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
    .collect();
  let mut text = String::new();
  let mut blank = 0;
  for line in lines {
    if line.is_empty() {
      blank += 1;
      if blank > 1 {
        continue;
      }
    } else {
      blank = 0;
    }
    text.push_str(&line);
    text.push('\n');
  }
  text.trim().to_owned()
}

/// A tag's attribute value (`tag` is between `<` and `>`).
fn attribute(tag: &str, name: &str) -> Option<String> {
  let lower = tag.to_ascii_lowercase();
  let at = lower.find(&format!("{name}="))? + name.len() + 1;
  let rest = &tag[at..];
  let value = match rest.chars().next()? {
    q @ ('"' | '\'') => rest[1..].split(q).next()?,
    _ => rest.split(|c: char| c.is_whitespace()).next()?,
  };
  Some(value.to_owned())
}

fn decode_entities(text: &str) -> String {
  if !text.contains('&') {
    return text.to_owned();
  }
  let mut out = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(amp) = rest.find('&') {
    out.push_str(&rest[..amp]);
    rest = &rest[amp..];
    let decoded = rest.find(';').filter(|&semi| semi <= 10).and_then(|semi| {
      let entity = &rest[1..semi];
      let ch = match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => entity
          .strip_prefix("#x")
          .or_else(|| entity.strip_prefix("#X"))
          .and_then(|hex| u32::from_str_radix(hex, 16).ok())
          .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
          .and_then(char::from_u32),
      }?;
      Some((ch, semi + 1))
    });
    match decoded {
      Some((ch, len)) => {
        out.push(ch);
        rest = &rest[len..];
      }
      None => {
        out.push('&');
        rest = &rest[1..];
      }
    }
  }
  out.push_str(rest);
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use axum::http::HeaderMap;
  use serde_json::json;

  // Computed with Svix's Python library (`svix.webhooks.Webhook.sign`):
  // id "msg_1", timestamp 1766400000, body `{"a":1}`.
  const SECRET: &str = "whsec_YWdlbnRtYWlsLXRlc3Qta2V5LTAxMjM0NTY3ODlhYg==";
  const SIG: &str = "v1,waD0moZM06egREXYRXd4Mc3NOvPKeL5TKfO3QnjHAMM=";

  fn headers(sig: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("svix-id", "msg_1".parse().unwrap());
    h.insert("svix-timestamp", "1766400000".parse().unwrap());
    h.insert("svix-signature", sig.parse().unwrap());
    h
  }

  #[test]
  fn a_svix_signed_delivery_verifies() {
    assert!(verify(&headers(SIG), br#"{"a":1}"#, SECRET, 1766400005).is_ok());
    assert!(verify(&headers(SIG), br#"{"a":2}"#, SECRET, 1766400005).is_err());
    assert!(verify(&headers(SIG), br#"{"a":1}"#, "whsec_b3RoZXI=", 1766400005).is_err());
  }

  #[test]
  fn only_new_mail_is_an_event() {
    let body = json!({"type": "event", "event_type": "message.received", "event_id": "ev_1",
                      "message": {"inbox_id": "triage@agentmail.to", "from": "Alerts <alerts@example.com>"},
                      "thread": {}});
    let event = parse_event(body.to_string().as_bytes()).unwrap().unwrap();
    assert_eq!(
      (event.event_id.as_str(), event.inbox_id.as_str()),
      ("ev_1", "triage@agentmail.to")
    );
    let sent =
      json!({"type": "event", "event_type": "message.sent", "event_id": "ev_2", "send": {}});
    assert_eq!(parse_event(sent.to_string().as_bytes()).unwrap(), None);
  }

  #[test]
  fn senders_match_by_address() {
    let senders = vec!["alerts@example.com".to_owned()];
    assert!(sender_allowed(
      &json!({"from": "Alerts <Alerts@Example.com>"}),
      &senders
    ));
    assert!(sender_allowed(
      &json!({"from": "alerts@example.com"}),
      &senders
    ));
    assert!(!sender_allowed(
      &json!({"from": "Admin <admin@example.com>"}),
      &senders
    ));
    assert!(!sender_allowed(&json!({}), &senders));
    assert!(sender_allowed(&json!({"from": "anyone@x.com"}), &[]));
  }

  #[test]
  fn mail_reads_as_text() {
    let html = r#"<html><head><style>p{}</style></head><body><p>Hi &amp; welcome</p>
      <a href="https://example.com/x?a=1&amp;b=2">Post</a><br>by &lt;u&gt; &#128512;<script>x()</script></body></html>"#;
    assert_eq!(
      html_to_text(html),
      "Hi & welcome\n\nPost (https://example.com/x?a=1&b=2)\nby <u> 😀"
    );
    let text = email_text(
      &json!({"from": "a@x.com", "to": ["b@y.com"], "subject": "S", "text": "plain", "html": ""}),
    );
    assert_eq!(text, "From: a@x.com\nTo: b@y.com\nSubject: S\n\nplain");
  }
}
