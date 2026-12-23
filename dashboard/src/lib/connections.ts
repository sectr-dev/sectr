/*
  The project's Connections view, as data: how users reach the agents
  (frontends), what else starts their sessions (connectors: outside
  services, from sectr.toml), the agents (one per route), and where they
  run (one Runs on node, from the active deployment). Only real nodes:
  every frontend here exists for every deployed route today.

  Also the endpoint-deployment helpers the dashboard shares with the CLI:
  the platform-by-host rule and the hints for wake failures. Both key on the
  server's error phrases, mirrored below from sectr_common::endpoint (a test
  checks they match). Pure: no runtime imports beyond view.ts, so
  `node --test` loads it directly.
*/

import type { App, Connector, Deployment, WakeSummary } from "./types";
import { aguiUrl } from "./view.ts";

/** The setup guide for running an agent on your own compute. */
export const ENDPOINT_GUIDE = "https://docs.sectr.dev/guides/your-own-compute/";
/** The HTTP API reference. */
export const API_REFERENCE = "https://docs.sectr.dev/reference/api/";

/** The server's endpoint error phrases (crates/sectr-common/src/endpoint.rs). */
export const PHRASES = {
  WAKE_FAILED: "endpoint wake failed:",
  DISABLED: "doesn't accept endpoint deployments",
  PRIVATE_ADDRESS: "resolves to a private address",
  COULD_NOT_CONNECT: "could not connect to",
  NO_ANSWER_IN_TIME: "didn't answer in time",
  ANSWERED_HTTP: "answered HTTP",
  WRONG_INGEST: "dialed a server that doesn't know this",
  DIAL_FAILED: "couldn't reach",
  WAKE_TIMEOUT: "did not start the turn within",
} as const;

export type Platform = "lambda" | "cloud-run" | "other";

/** Where an endpoint runs, as far as its URL's host tells (the same rule as
 *  `platform_of` in sectr-common). */
export function platformOf(url: string): Platform {
  let host: string;
  try {
    host = new URL(url).hostname;
  } catch {
    return "other";
  }
  const labels = host.toLowerCase().replace(/\.$/, "").split(".");
  const n = labels.length;
  if (
    n >= 5 &&
    labels[n - 4] === "lambda-url" &&
    labels[n - 2] === "on" &&
    labels[n - 1] === "aws"
  ) {
    return "lambda";
  }
  if (n >= 3 && labels[n - 2] === "run" && labels[n - 1] === "app") return "cloud-run";
  return "other";
}

/** The host of a URL, for compact display. */
export function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** Whether a session error is a failed wake of the deployment's endpoint. */
export function isWakeFailure(message: string): boolean {
  return message.startsWith(PHRASES.WAKE_FAILED);
}

/** The endpoint a wake failure names, when it names its host (the server
 *  writes `endpoint wake failed: <host> answered …`). */
export function endpointUrlIn(message: string): string | null {
  if (!isWakeFailure(message)) return null;
  const host = message.slice(PHRASES.WAKE_FAILED.length).trim().split(/\s+/)[0] ?? "";
  return host.includes(".") ? `https://${host}/` : null;
}

/** What to fix on the customer's side for a wake failure, or null. Without
 *  an `endpointUrl`, the platform comes from the host in the message. */
export function wakeHint(message: string, endpointUrl?: string | null): string | null {
  const url = endpointUrl ?? endpointUrlIn(message);
  const platform = url ? platformOf(url) : "other";
  if (message.includes(`${PHRASES.ANSWERED_HTTP} 403`)) {
    if (platform === "lambda") {
      return "A Lambda function URL needs auth type NONE, and a resource policy that lets anyone call lambda:InvokeFunctionUrl, and lambda:InvokeFunction only through the function URL (with the AWS CLI: `aws lambda add-permission … --invoked-via-function-url`).";
    }
    if (platform === "cloud-run") {
      return "The service must allow unauthenticated invocations (deploy it with --allow-unauthenticated).";
    }
    return "Your compute endpoint must accept requests without its own auth: Sectr's wake carries only the turn's token.";
  }
  if (message.includes(PHRASES.PRIVATE_ADDRESS)) {
    return "The server can only reach compute endpoints at public addresses.";
  }
  if (message.includes(PHRASES.COULD_NOT_CONNECT) || message.includes(PHRASES.NO_ANSWER_IN_TIME)) {
    return "Check the URL, and that the service is deployed and running.";
  }
  if (message.includes(PHRASES.WAKE_TIMEOUT)) {
    return "Your compute endpoint answered but never started the turn: its cold start may be too slow, or the image may not run `sectr-worker --serve`.";
  }
  if (message.includes(PHRASES.WRONG_INGEST)) {
    // `sectr init`'s name for the platform; unknown without a URL.
    const arg = url ? { lambda: "lambda", "cloud-run": "cloud-run", other: "container" }[platform] : "<platform>";
    return `The image's SECTR_INGEST_URL points at another server. Fix it in the Dockerfile, or rerun \`sectr init --endpoint ${arg} --force\` (it rewrites the Dockerfile and .dockerignore from scratch), then rebuild and redeploy the image.`;
  }
  return null;
}

export type FrontendKind = "http" | "ag-ui";

export interface FrontendNode {
  id: string;
  kind: FrontendKind;
  label: string;
  detail: string;
  /** The agent (route) this frontend serves. */
  route: string;
}

export type ConnectorKind = "composio" | "agentmail";

export interface ConnectorNode {
  id: string;
  kind: ConnectorKind;
  /** What it watches, for people: "GitHub · issue added", or the inbox. */
  label: string;
  /** Through what, and its name in sectr.toml. */
  detail: string;
  /** The agent (route) its sessions start on. */
  route: string;
  tone: "ok" | "warn" | "muted";
  /** Its activity when set up; else what's wrong. */
  status: string;
  /** The setup's own words, for a tooltip. */
  title: string;
  lastEventAt: string | null;
}

/** Composio toolkits whose names aren't just capitalized. */
const TOOLKIT_NAMES: Record<string, string> = {
  GITHUB: "GitHub",
  GITLAB: "GitLab",
  GMAIL: "Gmail",
  GOOGLECALENDAR: "Google Calendar",
  GOOGLEDRIVE: "Google Drive",
  HUBSPOT: "HubSpot",
  CLICKUP: "ClickUp",
};

/** A Composio trigger slug for people: `GITHUB_ISSUE_ADDED_EVENT` →
 *  "GitHub · issue added". */
export function triggerLabel(slug: string): string {
  const [toolkit = "", ...rest] = slug.replace(/_(EVENT|TRIGGER)$/, "").split("_");
  const name = TOOLKIT_NAMES[toolkit] ?? toolkit.charAt(0) + toolkit.slice(1).toLowerCase();
  return rest.length ? `${name} · ${rest.join(" ").toLowerCase()}` : name;
}

/** A connector as the diagram draws it. */
export function connectorNode(c: Connector): ConnectorNode {
  const kind: ConnectorKind = c.source === "agentmail" ? "agentmail" : "composio";
  const base = {
    id: `connector:${c.name}`,
    kind,
    label: kind === "agentmail" ? c.watches : triggerLabel(c.watches),
    detail: `${kind === "agentmail" ? "Email via AgentMail" : "via Composio"} · ${c.name}`,
    route: c.route,
    title: c.detail,
    lastEventAt: c.last_event_at,
  };
  if (c.status === "ready") {
    const parts = [`${c.sessions} ${c.sessions === 1 ? "session" : "sessions"}`];
    if (c.filtered > 0) parts.push(`${c.filtered} filtered`);
    return { ...base, tone: c.sessions + c.filtered > 0 ? "ok" : "muted", status: parts.join(" · ") };
  }
  if (c.status === "error") return { ...base, tone: "warn", status: c.detail || "Setup failed" };
  return { ...base, tone: "muted", status: "Set up at the next deploy" };
}

export interface AgentNode {
  route: string;
  description: string;
}

export type RunsOnKind = "lambda" | "cloud-run" | "endpoint" | "sectr" | "local" | "none";

export interface RunsOnNode {
  kind: RunsOnKind;
  title: string;
  detail: string;
  /** The endpoint URL, for endpoint deployments. */
  url: string | null;
  /** "v4" / "dev", or null with no active deployment. */
  version: string | null;
  /** The active deployment, whose wakes give the health line (endpoints
   *  only; null otherwise). */
  healthDeploymentId: string | null;
}

export type ConsoleMode = "server" | "dev";

/** The deployment the project's routes run on: the active one. */
export function activeDeployment(app: App): Deployment | null {
  return app.deployments.find((d) => d.active) ?? (app.latest_deployment.active ? app.latest_deployment : null);
}

/** A short name for where a project runs, for tight spaces (null with no
 *  active version). */
export function providerLabel(kind: RunsOnKind): string | null {
  switch (kind) {
    case "lambda":
      return "AWS Lambda";
    case "cloud-run":
      return "Google Cloud Run";
    case "endpoint":
      return "Compute endpoint";
    case "sectr":
      return "Sectr Run";
    case "local":
      return "Your machine";
    case "none":
      return null;
  }
}

/** The Runs on node for a project. `mode` is "dev" under `sectr dev`. */
export function runsOnFor(app: App, mode: ConsoleMode): RunsOnNode {
  if (mode === "dev") {
    return {
      kind: "local",
      title: "Your machine",
      detail: "sectr dev",
      url: null,
      version: "dev",
      healthDeploymentId: null,
    };
  }
  const active = activeDeployment(app);
  if (!active) {
    return {
      kind: "none",
      title: "No active version",
      detail: "Deploy to run this project",
      url: null,
      version: null,
      healthDeploymentId: null,
    };
  }
  const version = active.version === 0 ? "dev" : `v${active.version}`;
  if (active.endpoint_url) {
    const platform = platformOf(active.endpoint_url);
    const title =
      platform === "lambda"
        ? "Your AWS Lambda"
        : platform === "cloud-run"
          ? "Your Google Cloud Run"
          : "Your compute endpoint";
    return {
      kind: platform === "other" ? "endpoint" : platform,
      title,
      detail: active.endpoint_url,
      url: active.endpoint_url,
      version,
      healthDeploymentId: active.id,
    };
  }
  return {
    kind: "sectr",
    title: "Sectr Run",
    detail: "Managed by Sectr",
    url: null,
    version,
    healthDeploymentId: null,
  };
}

/** The project's diagram: two frontends per route (the AG-UI endpoint, for
 *  a non-empty path, then Sectr's HTTP API), the connectors on each route,
 *  one agent per route, one Runs on node wired to every agent. `base` is
 *  the public server base. */
export function deriveConnections(
  app: App,
  base: string,
  mode: ConsoleMode,
): { frontends: FrontendNode[]; connectors: ConnectorNode[]; agents: AgentNode[]; runsOn: RunsOnNode } {
  const frontends = app.routes.flatMap((r): FrontendNode[] => {
    const http: FrontendNode = {
      id: `http:${r.path}`,
      kind: "http",
      label: "Sectr HTTP API",
      detail: "POST /sessions",
      route: r.path,
    };
    return aguiUrl(app, r.path, base)
      ? [
          {
            id: `ag-ui:${r.path}`,
            kind: "ag-ui",
            label: "AG-UI",
            detail: "CopilotKit and others",
            route: r.path,
          },
          http,
        ]
      : [http];
  });
  // A connector on a route the deployment doesn't serve still shows, on
  // an agent node of its own: its sessions would fail, and that's worth
  // seeing.
  const connectors = (app.connectors ?? []).map(connectorNode);
  const routes = app.routes.map((r) => ({ route: r.path, description: r.description }));
  for (const c of connectors) {
    if (!routes.some((r) => r.route === c.route)) routes.push({ route: c.route, description: "Not in this deployment" });
  }
  return {
    frontends,
    connectors,
    agents: routes,
    runsOn: runsOnFor(app, mode),
  };
}

export interface HealthLine {
  tone: "ok" | "warn" | "muted";
  text: string;
  /** The newest failure, when some failed. */
  failure: WakeSummary["latest_failure"];
}

/** A deployment's wakes as the dashboard has them: the summary, null while
 *  loading (or with nothing to ask), or "error" when the fetch failed. */
export type Wakes = WakeSummary | null | "error";

/** The Runs on node's health line, or null while it loads. A failed fetch
 *  says so instead of loading forever. */
export function healthFor(wakes: Wakes): HealthLine | null {
  if (wakes === "error") return { tone: "muted", text: "Couldn't load recent wakes", failure: null };
  return wakes ? healthLine(wakes) : null;
}

/** The Runs on node's health line from a wakes summary. */
export function healthLine(summary: WakeSummary): HealthLine {
  if (summary.turns === 0) return { tone: "muted", text: "No turns yet", failure: null };
  if (summary.failed === 0) {
    return {
      tone: "ok",
      text: summary.turns === 1 ? "The last turn woke" : `Last ${summary.turns} turns woke`,
      failure: null,
    };
  }
  return {
    tone: "warn",
    text: `${summary.failed} of the last ${summary.turns} ${summary.turns === 1 ? "wake" : "wakes"} failed`,
    failure: summary.latest_failure,
  };
}
