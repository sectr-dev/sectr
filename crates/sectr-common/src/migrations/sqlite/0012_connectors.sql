-- Connectors: an outside service (Composio, AgentMail) starts sessions on an app
-- from its own webhook. sectr.toml declares them; the deployment manifest
-- carries the declarations, and these tables hold what Sectr keeps between
-- deploys and deliveries.

-- The webhook each source delivers to, per app: the source's id for the
-- subscription and its signing secret (a sealed box, like secrets).
CREATE TABLE connector_webhooks (
    app_id           TEXT NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    source           TEXT NOT NULL,
    subscription_id  TEXT NOT NULL,
    secret_encrypted TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    PRIMARY KEY (app_id, source)
);

-- Each declared connector's setup, as of the last deploy: the source's id
-- for what the connector watches (a Composio trigger instance, an AgentMail
-- inbox), and whether setup
-- worked ('ready') or not ('error', with the reason in detail).
CREATE TABLE connector_states (
    app_id      TEXT NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    source      TEXT NOT NULL,
    external_id TEXT NULL,
    status      TEXT NOT NULL,
    detail      TEXT NOT NULL DEFAULT '',
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (app_id, name)
);

-- Every delivery, keyed by `{source}:{the source's delivery id}` (AgentMail's
-- event_id, Composio's webhook-id): a redelivery of one
-- already seen is dropped. outcome: 'session' (session_id set), 'filtered',
-- 'ignored' (no connector matched) or 'failed'.
CREATE TABLE connector_deliveries (
    app_id      TEXT NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    delivery_id TEXT NOT NULL,
    connector   TEXT NULL,
    outcome     TEXT NOT NULL,
    session_id  TEXT NULL,
    received_at TEXT NOT NULL,
    PRIMARY KEY (app_id, delivery_id)
);
CREATE INDEX connector_deliveries_recent ON connector_deliveries (app_id, connector, received_at);
