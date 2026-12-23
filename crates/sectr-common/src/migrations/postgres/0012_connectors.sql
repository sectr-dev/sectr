-- Connectors: an outside service (Composio, AgentMail) starts sessions on an app
-- from its own webhook. sectr.toml declares them; the deployment manifest
-- carries the declarations, and these tables hold what Sectr keeps between
-- deploys and deliveries.

-- The webhook each source delivers to, per app: the source's id for the
-- subscription and its signing secret (a sealed box, like secrets).
CREATE TABLE connector_webhooks (
    app_id           uuid NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    source           text NOT NULL,
    subscription_id  text NOT NULL,
    secret_encrypted text NOT NULL,
    updated_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (app_id, source)
);

-- Each declared connector's setup, as of the last deploy: the source's id
-- for what the connector watches (a Composio trigger instance, an AgentMail
-- inbox), and whether setup
-- worked ('ready') or not ('error', with the reason in detail).
CREATE TABLE connector_states (
    app_id      uuid NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    name        text NOT NULL,
    source      text NOT NULL,
    external_id text NULL,
    status      text NOT NULL,
    detail      text NOT NULL DEFAULT '',
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (app_id, name)
);

-- Every delivery, keyed by `{source}:{the source's delivery id}` (AgentMail's
-- event_id, Composio's webhook-id): a redelivery of one
-- already seen is dropped. outcome: 'session' (session_id set), 'filtered',
-- 'ignored' (no connector matched) or 'failed'.
CREATE TABLE connector_deliveries (
    app_id      uuid NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    delivery_id text NOT NULL,
    connector   text NULL,
    outcome     text NOT NULL,
    session_id  uuid NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (app_id, delivery_id)
);
CREATE INDEX connector_deliveries_recent ON connector_deliveries (app_id, connector, received_at);
