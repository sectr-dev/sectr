//! Connectors: an outside service starts sessions on an app from its own
//! webhook, with no bridge code in between. Two sources so far: Composio
//! (its triggers: GitHub, Slack, Gmail and the rest of its catalog) and
//! AgentMail (mail arriving at an inbox).
//!
//! - **Declared** in sectr.toml as `[[connectors]]` (name, route, source,
//!   optional filter and prompt, and the source's own fields). The server
//!   parses them at deploy ([`parse`]) and the deployment manifest carries
//!   them, so a rollback brings its connectors back with it.
//! - **Set up** at deploy ([`set_up`]), with the app's own API key for the
//!   source (an app secret): for Composio, the project's webhook
//!   subscription to this server and a trigger instance per connector; for
//!   AgentMail, one webhook for the inboxes the connectors name. Each
//!   connector's outcome is stored and shown by the CLI and the dashboard;
//!   a failed setup doesn't fail the deploy.
//! - **Delivered** to `POST /connectors/{source}/{app_id}` ([`deliver`]):
//!   the signature is checked against the stored secret, redeliveries are
//!   dropped by delivery id, the event is matched to its connector (by
//!   trigger instance, or by inbox), the connector's filter applies, and a
//!   session starts on the connector's route with the event as its input.

pub mod agentmail;
pub mod composio;
pub(crate) mod signature;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use sectr_common::api::{NewSessionRequest, Origin, RequestScope};
use sectr_common::events::UserMessageInput;
use sectr_common::registry::{App, ConnectorState, Registry};

use crate::state::AppState;

/// The sources.
pub const COMPOSIO: &str = "composio";
pub const AGENTMAIL: &str = "agentmail";
const SOURCES: [&str; 2] = [COMPOSIO, AGENTMAIL];

/// The most of an event's payload a session's input carries.
const MAX_EVENT_BYTES: usize = 32 * 1024;

/// A `[[connectors]]` entry of sectr.toml, as the deployment manifest keeps
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorSpec {
  /// Unique within the app; lowercase letters, digits and dashes.
  pub name: String,
  /// The route its sessions start on.
  pub route: String,
  /// Where its events come from: `composio` or `agentmail`.
  pub source: String,
  /// Composio: the trigger type's slug (`GITHUB_ISSUE_ADDED_EVENT`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub trigger: Option<String>,
  /// Composio: the user whose connected account the trigger watches.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub user_id: Option<String>,
  /// Composio: the trigger's configuration (`{owner, repo}`).
  #[serde(default, skip_serializing_if = "Map::is_empty")]
  pub config: Map<String, Value>,
  /// AgentMail: the inbox whose new mail starts sessions.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub inbox: Option<String>,
  /// AgentMail: the only senders whose mail starts sessions (addresses).
  /// Empty: anyone's, and an inbox's address is public.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub senders: Vec<String>,
  /// Exact matches on the event's payload (Composio's `data`, AgentMail's
  /// `message`), by dotted path (`"action" = "opened"`): an event that
  /// misses one starts no session.
  #[serde(default, skip_serializing_if = "Map::is_empty")]
  pub filter: Map<String, Value>,
  /// The text before the event in the session's input.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt: Option<String>,
}

const COMMON_KEYS: &[&str] = &["name", "route", "source", "filter", "prompt"];

/// The keys a source adds.
fn source_keys(source: &str) -> &'static [&'static str] {
  match source {
    COMPOSIO => &["trigger", "user_id", "config"],
    AGENTMAIL => &["inbox", "senders"],
    _ => &[],
  }
}

impl ConnectorSpec {
  /// What it watches, for people: the trigger, or the inbox.
  pub fn watches(&self) -> String {
    match self.source.as_str() {
      AGENTMAIL => self.inbox.clone().unwrap_or_default(),
      _ => self.trigger.clone().unwrap_or_default(),
    }
  }
}

/// sectr.toml's `[[connectors]]`, checked.
pub fn parse(toml: &toml::Value) -> Result<Vec<ConnectorSpec>, String> {
  let Some(entries) = toml.get("connectors") else {
    return Ok(Vec::new());
  };
  let entries = entries
    .as_array()
    .ok_or("`connectors` must be an array of tables: write each one as [[connectors]]")?;
  let mut specs: Vec<ConnectorSpec> = Vec::new();
  for (i, entry) in entries.iter().enumerate() {
    let table = entry
      .as_table()
      .ok_or_else(|| format!("connectors[{i}] must be a table"))?;
    let label = table.get("name").and_then(toml::Value::as_str).map_or_else(
      || format!("connectors[{i}]"),
      |n| format!("connector {n:?}"),
    );
    let source = match table
      .get("source")
      .and_then(toml::Value::as_str)
      .map(str::trim)
    {
      Some(s) if SOURCES.contains(&s) => s.to_owned(),
      Some(s) => {
        return Err(format!(
          "{label}: source {s:?} isn't supported (only {})",
          SOURCES.map(|s| format!("{s:?}")).join(" or ")
        ));
      }
      None => return Err(format!("{label}: source is required")),
    };
    let known: Vec<&str> = COMMON_KEYS
      .iter()
      .chain(source_keys(&source))
      .copied()
      .collect();
    if let Some(unknown) = table.keys().find(|k| !known.contains(&k.as_str())) {
      return Err(format!(
        "{label}: {unknown:?} isn't a key of {source} connectors (known: {})",
        known.join(", ")
      ));
    }
    let string = |key: &str| -> Result<Option<String>, String> {
      match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_owned())),
        Some(_) => Err(format!("{label}: {key} must be a non-empty string")),
      }
    };
    let required = |key: &str| string(key)?.ok_or_else(|| format!("{label}: {key} is required"));
    let json_table = |key: &str| -> Result<Map<String, Value>, String> {
      match table.get(key) {
        None => Ok(Map::new()),
        Some(toml::Value::Table(t)) => match serde_json::to_value(t) {
          Ok(Value::Object(map)) => Ok(map),
          _ => Err(format!("{label}: {key} doesn't convert to JSON")),
        },
        Some(_) => Err(format!("{label}: {key} must be a table")),
      }
    };

    let name = required("name")?;
    if name.len() > 63
      || !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
      || !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
      return Err(format!(
        "{label}: the name must be lowercase letters, digits and dashes (at most 63)"
      ));
    }
    if specs.iter().any(|s| s.name == name) {
      return Err(format!("{label}: two connectors have this name"));
    }
    let route = required("route")?;
    if !route.starts_with('/') {
      return Err(format!("{label}: route must start with / (like \"/chat\")"));
    }
    let (mut trigger, mut user_id, mut inbox, mut senders) = (None, None, None, Vec::new());
    match source.as_str() {
      COMPOSIO => {
        let slug = required("trigger")?;
        if !slug
          .chars()
          .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
          return Err(format!(
            "{label}: trigger must be a Composio trigger slug, like \"GITHUB_ISSUE_ADDED_EVENT\""
          ));
        }
        trigger = Some(slug);
        user_id = Some(required("user_id")?);
      }
      _ => {
        let address = required("inbox")?;
        if !address.contains('@') {
          return Err(format!(
            "{label}: inbox must be the inbox's address, like \"triage@agentmail.to\""
          ));
        }
        inbox = Some(address);
        senders = match table.get("senders") {
          None => Vec::new(),
          Some(toml::Value::Array(list)) => list
            .iter()
            .map(|v| match v.as_str().map(str::trim) {
              Some(s) if s.contains('@') && !s.contains(['<', '>', ' ']) => Ok(s.to_owned()),
              _ => Err(format!(
                "{label}: senders must be addresses, like \"alerts@example.com\""
              )),
            })
            .collect::<Result<_, _>>()?,
          Some(_) => return Err(format!("{label}: senders must be an array of addresses")),
        };
      }
    }
    let filter = json_table("filter")?;
    if let Some((key, _)) = filter.iter().find(|(_, v)| v.is_object() || v.is_array()) {
      return Err(format!(
        "{label}: filter.{key} must be a string, number or boolean"
      ));
    }
    specs.push(ConnectorSpec {
      name,
      route,
      source,
      trigger,
      user_id,
      config: json_table("config")?,
      inbox,
      senders,
      filter,
      prompt: string("prompt")?,
    });
  }
  Ok(specs)
}

/// The connectors a deployment manifest declares.
pub fn declared(manifest: &Value) -> Vec<ConnectorSpec> {
  manifest
    .get("connectors")
    .and_then(|c| serde_json::from_value(c.clone()).ok())
    .unwrap_or_default()
}

/// Whether an event passes a connector's filter: every path is present in
/// `data` and equal.
pub fn passes(filter: &Map<String, Value>, data: &Value) -> bool {
  filter.iter().all(|(path, want)| {
    path
      .split('.')
      .try_fold(data, |node, key| node.get(key))
      .is_some_and(|got| got == want)
  })
}

/// A session's input for an event: the prompt, then the event (`event`:
/// the source's rendering of it).
pub fn input_for(spec: &ConnectorSpec, event: &str) -> String {
  let prompt = spec
    .prompt
    .clone()
    .unwrap_or_else(|| match spec.source.as_str() {
      AGENTMAIL => format!(
        "New mail at {} (Sectr connector {:?}):",
        spec.watches(),
        spec.name
      ),
      _ => format!(
        "The Composio trigger {} fired (Sectr connector {:?}). Its event:",
        spec.watches(),
        spec.name
      ),
    });
  let mut event = event.to_owned();
  if event.len() > MAX_EVENT_BYTES {
    let mut cut = MAX_EVENT_BYTES;
    while !event.is_char_boundary(cut) {
      cut -= 1;
    }
    event.truncate(cut);
    event.push_str("\n… (cut)");
  }
  format!("{prompt}\n\n{event}")
}

/// Where a source delivers an app's events.
pub fn delivery_url(public_url: &str, source: &str, app_id: Uuid) -> String {
  format!(
    "{}/connectors/{source}/{app_id}",
    public_url.trim_end_matches('/')
  )
}

/// Set up a deploy's connectors and store how each went. Never fails the
/// deploy: a connector that couldn't be set up is stored as an error.
pub async fn set_up(state: &AppState, app: &App, specs: &[ConnectorSpec]) -> Vec<ConnectorState> {
  let registry = state.registry();
  let previous = registry
    .list_connector_states(app.id)
    .await
    .unwrap_or_default();
  if specs.is_empty() && previous.is_empty() {
    return Vec::new();
  }
  let secrets = match registry.resolve_secrets(app.id).await {
    Ok(secrets) => secrets,
    Err(e) => {
      tracing::warn!(error = %e, "connectors: couldn't read the app's secrets");
      Vec::new()
    }
  };
  let mut states = Vec::new();
  for source in SOURCES {
    let mine: Vec<&ConnectorSpec> = specs.iter().filter(|s| s.source == source).collect();
    let had: Vec<&ConnectorState> = previous.iter().filter(|s| s.source == source).collect();
    if mine.is_empty() && had.is_empty() {
      continue;
    }
    let key_name = match source {
      COMPOSIO => composio::API_KEY_SECRET,
      _ => agentmail::API_KEY_SECRET,
    };
    let key = secrets
      .iter()
      .find(|(name, _)| name == key_name)
      .map(|(_, value)| value.expose().to_owned());
    let setup = Setup {
      state,
      app,
      key: key.as_deref(),
      key_name,
    };
    states.extend(match source {
      COMPOSIO => setup.composio(&mine, &had).await,
      _ => setup.agentmail(&mine).await,
    });
  }
  if let Err(e) = registry.set_connector_states(app.id, &states).await {
    tracing::error!(error = %e, "connectors: couldn't store the setup");
  }
  states
}

/// One source's setup at a deploy.
struct Setup<'a> {
  state: &'a AppState,
  app: &'a App,
  /// The app's API key for the source, if it set one.
  key: Option<&'a str>,
  key_name: &'static str,
}

impl Setup<'_> {
  /// Where the source delivers, and the key: or every connector's error.
  fn ready(
    &self,
    mine: &[&ConnectorSpec],
    source: &str,
  ) -> Result<(String, &str), Vec<ConnectorState>> {
    let all = |detail: String| -> Vec<ConnectorState> {
      mine
        .iter()
        .map(|spec| state_of(spec, None, ConnectorState::ERROR, detail.clone()))
        .collect()
    };
    let Some(public_url) = &self.state.config().connectors.public_url else {
      return Err(all(
        "this server doesn't set up connectors (its SECTR_PUBLIC_URL is not set)".into(),
      ));
    };
    let Some(key) = self.key else {
      return Err(all(format!(
        "set the app secret {name} (`sectr secrets set {name}`), then deploy again",
        name = self.key_name
      )));
    };
    Ok((delivery_url(public_url, source, self.app.id), key))
  }

  async fn store_webhook(&self, source: &str, id: &str, secret: String) -> Result<(), String> {
    self
      .state
      .registry()
      .set_connector_webhook(
        self.app.id,
        source,
        id,
        sectr_common::secret::Secret::new(secret),
      )
      .await
      .map_err(|e| format!("couldn't store the webhook's secret: {e}"))
  }

  async fn composio(
    &self,
    mine: &[&ConnectorSpec],
    had: &[&ConnectorState],
  ) -> Vec<ConnectorState> {
    let config = &self.state.config().connectors;
    let mut states = Vec::with_capacity(mine.len());
    if !mine.is_empty() {
      match self.ready(mine, COMPOSIO) {
        Err(errors) => states = errors,
        Ok((url, key)) => {
          let client = composio::Client::new(&config.composio_api_url, key);
          let subscribed = match client.ensure_subscription(&url).await {
            Ok((id, secret)) => self.store_webhook(COMPOSIO, &id, secret).await,
            Err(e) => Err(format!("couldn't set up Composio's webhook: {e}")),
          };
          for spec in mine {
            states.push(match &subscribed {
              Err(e) => state_of(spec, None, ConnectorState::ERROR, e.clone()),
              Ok(()) => {
                let trigger = spec.trigger.as_deref().unwrap_or_default();
                let user_id = spec.user_id.as_deref().unwrap_or_default();
                match client.upsert_trigger(trigger, user_id, &spec.config).await {
                  Ok(id) => state_of(
                    spec,
                    Some(id.clone()),
                    ConnectorState::READY,
                    format!("Composio trigger {id}"),
                  ),
                  Err(e) => state_of(
                    spec,
                    None,
                    ConnectorState::ERROR,
                    format!("couldn't create the trigger: {e}"),
                  ),
                }
              }
            });
          }
        }
      }
    }
    // Triggers of connectors this deploy dropped stop firing, when the key
    // allows (best effort: their deliveries are ignored either way).
    if let (Some(key), true) = (self.key, config.public_url.is_some()) {
      let client = composio::Client::new(&config.composio_api_url, key);
      for old in had {
        let Some(id) = &old.external_id else { continue };
        if states.iter().any(|s| s.external_id.as_deref() == Some(id)) {
          continue;
        }
        if let Err(e) = client.disable_trigger(id).await {
          tracing::warn!(error = %e, trigger_id = %id, "connectors: couldn't disable a dropped trigger");
        }
      }
    }
    states
  }

  async fn agentmail(&self, mine: &[&ConnectorSpec]) -> Vec<ConnectorState> {
    let config = &self.state.config().connectors;
    if mine.is_empty() {
      // The last AgentMail connector is gone: so is the webhook, when the
      // key allows (best effort: its deliveries are ignored either way).
      let stored = self
        .state
        .registry()
        .connector_webhook(self.app.id, AGENTMAIL)
        .await;
      if let (Some(key), Ok(Some(webhook))) = (self.key, stored) {
        let client = agentmail::Client::new(&config.agentmail_api_url, key);
        if let Err(e) = client.delete_webhook(&webhook.subscription_id).await {
          tracing::warn!(error = %e, "connectors: couldn't delete a dropped AgentMail webhook");
        }
      }
      return Vec::new();
    }
    let (url, key) = match self.ready(mine, AGENTMAIL) {
      Ok(ready) => ready,
      Err(errors) => return errors,
    };
    let client = agentmail::Client::new(&config.agentmail_api_url, key);
    let mut inboxes: Vec<String> = mine.iter().filter_map(|s| s.inbox.clone()).collect();
    inboxes.sort();
    inboxes.dedup();
    let subscribed = match client.ensure_webhook(&url, &inboxes).await {
      Ok((id, secret)) => self.store_webhook(AGENTMAIL, &id, secret).await,
      Err(e) => Err(format!("couldn't set up AgentMail's webhook: {e}")),
    };
    mine
      .iter()
      .map(|spec| match &subscribed {
        Err(e) => state_of(spec, None, ConnectorState::ERROR, e.clone()),
        Ok(()) => {
          let inbox = spec.watches();
          let detail = match spec.senders.as_slice() {
            [] => format!("AgentMail inbox {inbox}"),
            senders => format!("AgentMail inbox {inbox}, from {}", senders.join(", ")),
          };
          state_of(spec, Some(inbox), ConnectorState::READY, detail)
        }
      })
      .collect()
  }
}

fn state_of(
  spec: &ConnectorSpec,
  external_id: Option<String>,
  status: &str,
  detail: String,
) -> ConnectorState {
  ConnectorState {
    name: spec.name.clone(),
    source: spec.source.clone(),
    external_id,
    status: status.to_owned(),
    detail,
    updated_at: Utc::now(),
  }
}

/// A connector's setup as the deploy answers carry it.
#[derive(Debug, Serialize)]
pub struct SetupDto {
  pub name: String,
  pub status: String,
  pub detail: String,
}

impl From<&ConnectorState> for SetupDto {
  fn from(state: &ConnectorState) -> Self {
    SetupDto {
      name: state.name.clone(),
      status: state.status.clone(),
      detail: state.detail.clone(),
    }
  }
}

/// `POST /connectors/{source}/{app_id}`: anonymous; the source's signature
/// is the credential.
pub async fn deliver(
  State(state): State<AppState>,
  Path((source, app_id)): Path<(String, Uuid)>,
  headers: HeaderMap,
  body: Bytes,
) -> Response {
  let ack = |answer: Answer| (StatusCode::OK, Json(answer)).into_response();
  if !SOURCES.contains(&source.as_str()) {
    return StatusCode::NOT_FOUND.into_response();
  }
  let registry = state.registry();
  let Ok(app) = registry.get_app(app_id).await else {
    return StatusCode::NOT_FOUND.into_response();
  };
  let Ok(Some(webhook)) = registry.connector_webhook(app.id, &source).await else {
    return StatusCode::NOT_FOUND.into_response();
  };
  let secret = webhook.secret.expose();
  let now = Utc::now().timestamp();
  let checked = match source.as_str() {
    COMPOSIO => composio::verify(&headers, &body, secret, now).and_then(|delivery_id| {
      Ok(
        composio::parse_event(&body)?
          .map(|event| (delivery_id, event.trigger_id.clone(), Event::Trigger(event))),
      )
    }),
    _ => agentmail::verify(&headers, &body, secret, now).and_then(|()| {
      Ok(agentmail::parse_event(&body)?.map(|mail| {
        (
          mail.event_id.clone(),
          mail.inbox_id.clone(),
          Event::Mail(mail),
        )
      }))
    }),
  };
  let (delivery_id, key, event) = match checked {
    Ok(Some(checked)) => checked,
    Ok(None) => {
      return ack(Answer {
        ignored: Some("not an event that starts sessions"),
        ..Answer::default()
      });
    }
    Err(e) => {
      tracing::warn!(app_id = %app.id, source, error = %e, "connector delivery refused");
      return (StatusCode::UNAUTHORIZED, e).into_response();
    }
  };
  // Stored by source, so two sources' ids can't collide.
  let stored_id = format!("{source}:{delivery_id}");
  match registry.record_connector_delivery(app.id, &stored_id).await {
    Ok(true) => {}
    Ok(false) => {
      return ack(Answer {
        duplicate: Some(delivery_id),
        ..Answer::default()
      });
    }
    Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
  }
  let outcome = start(&state, registry.as_ref(), &app, &source, &key, &event).await;
  let mut answer = Answer::default();
  let (connector, label, session_id) = match &outcome {
    Delivered::Session {
      connector,
      session_id,
    } => {
      answer.session_id = Some(*session_id);
      (Some(connector.as_str()), "session", Some(*session_id))
    }
    Delivered::Filtered { connector } => {
      answer.filtered = Some(connector.clone());
      (Some(connector.as_str()), "filtered", None)
    }
    Delivered::Ignored => {
      answer.ignored = Some("no connector for this event");
      (None, "ignored", None)
    }
    Delivered::Failed { connector, error } => {
      tracing::warn!(app_id = %app.id, connector, error, "connector delivery didn't start a session");
      answer.error = Some(error.clone());
      (Some(connector.as_str()), "failed", None)
    }
  };
  if let Err(e) = registry
    .set_connector_delivery_outcome(app.id, &stored_id, connector, label, session_id)
    .await
  {
    tracing::warn!(error = %e, "connectors: couldn't record a delivery's outcome");
  }
  ack(answer)
}

/// What a delivery's `200` says it did (for the source's delivery logs).
#[derive(Debug, Default, Serialize)]
struct Answer {
  #[serde(skip_serializing_if = "Option::is_none")]
  session_id: Option<Uuid>,
  #[serde(skip_serializing_if = "Option::is_none")]
  duplicate: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  filtered: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  ignored: Option<&'static str>,
  #[serde(skip_serializing_if = "Option::is_none")]
  error: Option<String>,
}

/// A checked delivery's event.
enum Event {
  Trigger(composio::TriggerEvent),
  Mail(agentmail::MailEvent),
}

impl Event {
  /// What a connector's filter reads.
  fn payload(&self) -> &Value {
    match self {
      Event::Trigger(event) => &event.data,
      Event::Mail(mail) => &mail.message,
    }
  }

  /// Whether the connector takes it at all, before its filter.
  fn admits(&self, spec: &ConnectorSpec) -> bool {
    match self {
      Event::Trigger(_) => true,
      Event::Mail(mail) => agentmail::sender_allowed(&mail.message, &spec.senders),
    }
  }

  /// The event as the session reads it.
  fn text(&self) -> String {
    match self {
      Event::Trigger(event) => serde_json::to_string_pretty(&event.data).unwrap_or_default(),
      Event::Mail(mail) => agentmail::email_text(&mail.message),
    }
  }
}

enum Delivered {
  Session { connector: String, session_id: Uuid },
  Filtered { connector: String },
  Ignored,
  Failed { connector: String, error: String },
}

/// Start the session for an event `key` (its trigger instance or inbox)
/// matched: on the first of the serving deployment's connectors for it
/// that takes it.
async fn start(
  state: &AppState,
  registry: &dyn Registry,
  app: &App,
  source: &str,
  key: &str,
  event: &Event,
) -> Delivered {
  let Ok(Some(deployment)) = registry.active_deployment(app.id).await else {
    return Delivered::Ignored;
  };
  let states = registry
    .list_connector_states(app.id)
    .await
    .unwrap_or_default();
  let matching: Vec<ConnectorSpec> = declared(&deployment.manifest)
    .into_iter()
    .filter(|spec| {
      spec.source == source
        && states
          .iter()
          .any(|s| s.name == spec.name && s.external_id.as_deref() == Some(key))
    })
    .collect();
  let Some(first) = matching.first() else {
    return Delivered::Ignored;
  };
  let Some(spec) = matching
    .iter()
    .find(|spec| event.admits(spec) && passes(&spec.filter, event.payload()))
  else {
    return Delivered::Filtered {
      connector: first.name.clone(),
    };
  };
  let name = spec.name.clone();
  let input = match UserMessageInput::try_from(input_for(spec, &event.text())) {
    Ok(input) => input,
    Err(e) => {
      return Delivered::Failed {
        connector: name,
        error: e.to_string(),
      };
    }
  };
  let scope = RequestScope {
    org_id: Some(app.org_id),
    app_id: Some(app.id),
    origin: Origin::Api,
    external_user_id: None,
    user_token: None,
  };
  let request = NewSessionRequest {
    app: app.id.to_string(),
    route: spec.route.clone(),
    input,
  };
  match state.service().create_session(request, scope).await {
    Ok(session_id) => Delivered::Session {
      connector: name,
      session_id,
    },
    Err(e) => Delivered::Failed {
      connector: name,
      error: e.to_string(),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn toml(text: &str) -> toml::Value {
    toml::from_str(text).unwrap()
  }

  const GOOD: &str = r#"
    [[connectors]]
    name = "new-issues"
    route = "/chat"
    source = "composio"
    trigger = "GITHUB_ISSUE_ADDED_EVENT"
    user_id = "user-1"
    config = { owner = "octo", repo = "demo" }
    filter = { action = "opened" }
  "#;

  #[test]
  fn parses_a_composio_connector() {
    let specs = parse(&toml(GOOD)).unwrap();
    assert_eq!(specs.len(), 1);
    assert_eq!(
      specs[0].config,
      json!({"owner": "octo", "repo": "demo"})
        .as_object()
        .unwrap()
        .clone()
    );
    assert_eq!(specs[0].prompt, None);
    assert!(parse(&toml("[app]\nname = \"x\"")).unwrap().is_empty());
    // What the manifest keeps reads back the same.
    let manifest = json!({ "connectors": serde_json::to_value(&specs).unwrap() });
    assert_eq!(declared(&manifest), specs);
  }

  #[test]
  fn rejects_mistakes() {
    for (change, error) in [
      (
        ("source = \"composio\"", "source = \"zapier\""),
        "isn't supported",
      ),
      (
        (
          "user_id = \"user-1\"",
          "user_id = \"user-1\"\n    inbox = \"a@b.c\"",
        ),
        "\"inbox\" isn't a key of composio",
      ),
      (
        ("route = \"/chat\"", "route = \"chat\""),
        "must start with /",
      ),
      (
        ("name = \"new-issues\"", "name = \"New Issues\""),
        "lowercase",
      ),
      (
        (
          "trigger = \"GITHUB_ISSUE_ADDED_EVENT\"",
          "trigger = \"github issue\"",
        ),
        "trigger slug",
      ),
      (
        ("user_id = \"user-1\"", "userid = \"user-1\""),
        "isn't a key",
      ),
      (
        (
          "filter = { action = \"opened\" }",
          "filter = { action = [\"opened\"] }",
        ),
        "string, number or boolean",
      ),
    ] {
      let err = parse(&toml(&GOOD.replace(change.0, change.1))).unwrap_err();
      assert!(err.contains(error), "{change:?}: {err}");
    }
    let twice = format!("{GOOD}{GOOD}");
    assert!(parse(&toml(&twice)).unwrap_err().contains("two connectors"));
  }

  #[test]
  fn parses_an_agentmail_connector() {
    let mail = r#"
      [[connectors]]
      name = "mentions"
      route = "/triage"
      source = "agentmail"
      inbox = "triage@agentmail.to"
      senders = ["alerts@example.com"]
    "#;
    let spec = parse(&toml(mail)).unwrap().remove(0);
    assert_eq!(spec.inbox.as_deref(), Some("triage@agentmail.to"));
    assert_eq!(spec.senders, ["alerts@example.com"]);
    assert_eq!((spec.trigger, spec.user_id), (None, None));
    let bad = mail.replace("\"alerts@example.com\"", "\"Alerts <alerts@example.com>\"");
    assert!(
      parse(&toml(&bad))
        .unwrap_err()
        .contains("senders must be addresses")
    );
    let bad = mail.replace("inbox = \"triage@agentmail.to\"", "trigger = \"X\"");
    assert!(
      parse(&toml(&bad))
        .unwrap_err()
        .contains("\"trigger\" isn't a key of agentmail")
    );
  }

  #[test]
  fn filters_match_exactly_by_path() {
    let filter = json!({"action": "opened", "issue.labels.count": 0})
      .as_object()
      .unwrap()
      .clone();
    assert!(passes(
      &filter,
      &json!({"action": "opened", "issue": {"labels": {"count": 0}}})
    ));
    assert!(!passes(
      &filter,
      &json!({"action": "closed", "issue": {"labels": {"count": 0}}})
    ));
    assert!(
      !passes(&filter, &json!({"action": "opened"})),
      "a missing path fails"
    );
    assert!(
      passes(&Map::new(), &json!(null)),
      "no filter passes everything"
    );
  }

  #[test]
  fn input_is_the_prompt_then_the_event() {
    let mut spec = parse(&toml(GOOD)).unwrap().remove(0);
    let input = input_for(&spec, "{\"number\": 7}");
    assert!(
      input.starts_with("The Composio trigger GITHUB_ISSUE_ADDED_EVENT fired"),
      "{input}"
    );
    assert!(input.ends_with("\n\n{\"number\": 7}"), "{input}");
    spec.prompt = Some("Triage this issue.".into());
    let input = input_for(&spec, &"é".repeat(MAX_EVENT_BYTES));
    assert!(input.starts_with("Triage this issue.\n\n"));
    assert!(input.ends_with("… (cut)") && input.len() < MAX_EVENT_BYTES + 100);
  }
}
