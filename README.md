<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/logo-dark.png">
    <img alt="Sectr" src=".github/assets/logo-light.png" width="300">
  </picture>
</p>

<h3 align="center">Stores, streams and resumes AI agent conversations.</h3>

<p align="center">
  <a href="https://docs.sectr.dev"><b>Docs</b></a> ·
  <a href="https://sectr.dev"><b>Website</b></a> ·
  <a href="https://sectr.dev/discord"><b>Discord</b></a> ·
  <a href="https://www.youtube.com/watch?v=H-y3wynkKc0"><b>Walkthrough video</b></a> ·
  <a href="#quick-start"><b>Try it without an account</b></a>
</p>

<p align="center">
  <a href="./LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/github/license/sectr-dev/sectr?style=flat-square&labelColor=18181b&color=f5a866"></a>
  <a href="https://github.com/sectr-dev/sectr/tags"><img alt="Latest release" src="https://img.shields.io/github/v/tag/sectr-dev/sectr?sort=semver&label=release&style=flat-square&labelColor=18181b&color=f5a866"></a>
  <a href="https://pypi.org/project/sectr/"><img alt="PyPI" src="https://img.shields.io/pypi/v/sectr?label=pypi&style=flat-square&labelColor=18181b&color=f5a866"></a>
  <a href="https://sectr.dev/discord"><img alt="Discord" src="https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white&style=flat-square&labelColor=18181b"></a>
</p>

Sectr is the missing database and coordinator between an AI agent's frontend
and its compute. Keep the agent you wrote with the OpenAI Agents SDK, LangGraph
or Pydantic AI and add two lines of code. Sectr streams every token to your
frontend, stores the whole conversation, and durably suspends and resumes your
agent when it needs to wait.
Run it on Sectr Run or your own serverless compute, or
self-host the whole stack (Apache-2.0).

Every agent you write gets the same APIs, durability, observability and debugging, whatever its framework or compute. Managed agents, but with freedom.

> **Beta.** APIs and docs will still change. Questions and bug reports are
> welcome in [Discord](https://sectr.dev/discord) or
> [issues](https://github.com/sectr-dev/sectr/issues).

<p align="center">
  <img alt="In a terminal, sectr init scaffolds a support agent and sectr dev starts it. In the dev chat UI, asked to refund a broken order, the agent looks the order up and calls the refund tool, and the turn pauses on 'Approval required'. After a click on Approve it resumes and finishes, while the journal on the right fills with every event. Back in the terminal, sectr deploy ships the agent and prints its live URL." src=".github/assets/demo.gif" width="100%">
</p>
<p align="center"><sub>The core loop: <code>sectr init</code> to scaffold, <code>sectr dev</code> to test your agent, <code>sectr deploy</code> to put it live. Waits and the deploy build are sped up.</sub></p>

## Features

- **Streamed and stored:** your UI gets every token live, and the whole conversation is kept.
- **Suspend and resume:** a waiting agent scales to zero, then resumes exactly, no matter how much later.
- **Built-in approvals:** gate a tool the way your framework does, and Sectr orchestrates waiting and resumption.
- **One API for every agent:** an AG-UI endpoint for CopilotKit and other frontends, plus HTTP and SSE, regardless of framework or compute provider.
- **Bring your framework:** the OpenAI Agents SDK, LangGraph and Pydantic AI, with more [planned](#agent-frameworks).
- **Run it anywhere:** Sectr Run, Lambda, Cloud Run or your containers, or self-host it all.

## Quick start

No account or model key needed. The CLI's dev server runs everything on your
machine, and the starter agent uses a mock model until you
give it a key.

```sh
curl -fsSL https://sectr.dev/install.sh | sh   # install the CLI
sectr init my-agent && cd my-agent             # starter code
sectr dev                                      # dev server, with a chat UI
```

When you want to ship, just run `sectr auth login` and `sectr deploy`.
[Your first agent](https://docs.sectr.dev/getting-started/first-agent/) walks
through the whole experience.

### Already have an agent?

All you need to do is add two lines, plus imports, and your existing agent is
debuggable and deployable on Sectr:

```diff
  from agents import Agent, function_tool
+ from sectr import AgentApp
+ from sectr.adapters.openai_agents import openai_agents

  # ... your existing agent code:
  @function_tool(needs_approval=True)  # a person approves each refund
  async def refund(order_id: str) -> str: ...

  agent = Agent(name="support", instructions="...", tools=[refund])

+ app = AgentApp(name="support")
+ app.add_route("/chat", openai_agents(agent))
```

## Build with a coding agent

Using Claude Code, Codex, Cursor or another coding agent? Give it the Sectr
skill so your agent can look up the CLI, SDK and API while
it works on your project.

```sh
npx skills add sectr-dev/skills   # this project; add -g for all your projects
```

## Agent frameworks

| Framework                                                              | Language   | Status                                | Sectr docs                                                      |
| ---------------------------------------------------------------------- | ---------- | ------------------------------------- | --------------------------------------------------------------- |
| [OpenAI Agents SDK](https://openai.github.io/openai-agents-python/)    | Python     | ✅ Supported                          | [Guide](https://docs.sectr.dev/getting-started/openai-agents/)  |
| [LangGraph](https://docs.langchain.com/oss/python/langgraph/overview)  | Python     | ✅ Supported, for ReAct-shaped graphs | [Guide](https://docs.sectr.dev/getting-started/langgraph/)      |
| [Pydantic AI](https://ai.pydantic.dev/)                                | Python     | ✅ Supported                          | [Guide](https://docs.sectr.dev/getting-started/pydantic-ai/)    |
| No framework: your own agent loop                                      | Python     | ✅ Supported                          | [Reference](https://docs.sectr.dev/reference/sdk/no-framework/) |
| [Claude Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview) | Python     | 🛠️ Planned                            |                                                                 |
| [Strands Agents](https://strandsagents.com/)                           | Python     | 🛠️ Planned                            |                                                                 |
| [Google ADK](https://adk.dev/)                                         | Python     | 🛠️ Planned                            |                                                                 |
| [CrewAI](https://docs.crewai.com/)                                     | Python     | 🛠️ Planned                            |                                                                 |
| [Mastra](https://mastra.ai/docs)                                       | TypeScript | 🛠️ Planned                            |                                                                 |
| [Vercel AI SDK](https://ai-sdk.dev/docs)                               | TypeScript | 🛠️ Planned                            |                                                                 |

Whichever framework you use, your frontend sees the same API.

[Choosing a framework](https://docs.sectr.dev/guides/framework-adapters/) lists
precise compatibility for each. Want one that isn't here? Say so in
[Discord](https://sectr.dev/discord) or open an
[issue](https://github.com/sectr-dev/sectr/issues).

## Deployment topologies

Choose where your agent runs and where its conversations are stored. Whichever
you choose, your frontend talks to the same API: the same sessions, journal,
approvals and AG-UI endpoint. Multi-cloud and multi-framework, without your
frontend ever knowing.

| How you run it                                                                           | Where your agent's code runs                            | Where conversations are stored |
| ---------------------------------------------------------------------------------------- | ------------------------------------------------------- | ------------------------------ |
| [Cloud, on Sectr Run](https://docs.sectr.dev/getting-started/first-agent/) (the default) | Sectr's sandboxes, one per turn                         | Sectr                          |
| [Cloud, on your own compute](https://docs.sectr.dev/guides/your-own-compute/)            | Your AWS Lambda, Google Cloud Run or container platform | Sectr                          |
| [Self-hosted](https://docs.sectr.dev/guides/self-hosting/)                               | Your machine, with Docker                               | Your Postgres                  |

To self-host, you need Docker with the Compose plugin:

```sh
git clone https://github.com/sectr-dev/sectr && cd sectr/selfhost
./setup.sh && docker compose up -d
```

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/how-it-works-dark.svg">
    <img alt="Your frontend sends messages and approvals to Sectr and gets a live stream back over SSE and AG-UI. Inside Sectr, the journal stores each conversation and the coordinator runs turns. Sectr invokes your agent for each turn with the transcript, and your agent streams events back. Your agent runs on Sectr Run, AWS Lambda, Google Cloud Run or your own containers." src=".github/assets/how-it-works-light.svg" width="100%">
  </picture>
</p>

- **Data.** Every message, tool call and approval goes into one transcript, the
  journal. Your chat UI reads it live, and your agent resumes from it.
- **Coordination.** Sectr decides when your agent runs. It invokes the agent
  for each turn with the transcript, suspends it while a person decides, and
  resumes it later. Your agent's compute holds no state, so you can run it
  wherever you like.

## What it replaces

An agent framework gives you the loop. Putting that agent in front of users
usually means assembling the rest yourself, piece by piece. Sectr is that rest,
as one service:

| The piece                 | Assembled yourself                                                                   | With Sectr                                                                     |
| ------------------------- | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------ |
| Streaming to the frontend | A broker such as Redis pub/sub, plus your own reconnect and replay                   | SSE and AG-UI, served from the journal; a reconnect picks up where it left off |
| Storing conversations     | Postgres tables for messages and tool calls, kept in sync with the framework's state | One journal per session, read by both the chat UI and the agent                |
| Durability                | Temporal, Inngest or a checkpointer, with the agent rebuilt around it                | Each turn resumes from the journal, with your agent code unchanged             |
| Waiting on a person       | Approval tables, polling, and a worker held open or a timeout                        | Gate the tool: the turn suspends at zero compute and resumes on the decision   |
| Debugging                 | Logs from each of those systems, stitched together                                   | One timeline per session, every event in order                                 |
| Deploying                 | Each of the above, deployed and scaled                                               | `sectr deploy`, or your own Lambda, Cloud Run or containers                    |

## How it compares

- **Managed agent platforms** each favor one framework or tie you to one cloud.
  LangSmith Deployment (formerly LangGraph Platform) is built around LangGraph:
  other frameworks run wrapped as one task per turn, with coarser durability,
  and self-hosting it needs an Enterprise plan or a license key
  ([full comparison](https://sectr.dev/compare/langsmith-deployment/)). AWS Bedrock AgentCore runs any framework, but only on AWS,
  and doesn't checkpoint or resume a paused agent. Google's Vertex AI Agent
  Engine runs only on Google Cloud, and keeps each framework's state in that
  framework's own format. Cloudflare's Agents SDK is TypeScript, on Cloudflare.
  Sectr runs OpenAI Agents SDK, LangGraph and Pydantic AI agents behind one API,
  on the compute you choose, and self-hosting it is Apache-2.0.
- **Temporal, Restate and Vercel Workflow** make you restructure your agent into
  workflows and steps. What they make durable is the execution history, not the
  conversation, so teams still store every conversation a second time for the
  chat UI. With Sectr, your agent stays as you wrote it, and the conversation is
  the one durable record.
- **LangSmith and Langfuse** keep transcripts to look at afterwards. Sectr's
  transcript is operational: it serves the chat UI, and the agent resumes from
  it.

There's more in the [FAQ](https://sectr.dev/#faq).

## Documentation

| Topic                                           | Guide                                                                                   |
| ----------------------------------------------- | --------------------------------------------------------------------------------------- |
| Install the CLI and log in                      | [Setting up](https://docs.sectr.dev/getting-started/install/)                           |
| A project from start to deploy                  | [Your first agent](https://docs.sectr.dev/getting-started/first-agent/)                 |
| Run and debug an agent on your machine          | [Local dev](https://docs.sectr.dev/guides/local-dev/)                                   |
| Gate tools and decide from your own app         | [Approvals](https://docs.sectr.dev/guides/approvals/)                                   |
| CopilotKit or your own chat UI                  | [Connecting your frontend](https://docs.sectr.dev/getting-started/connecting-frontend/) |
| Model keys and other secrets                    | [Secrets](https://docs.sectr.dev/guides/secrets/)                                       |
| Agents on Lambda, Cloud Run or containers       | [Your own compute](https://docs.sectr.dev/guides/your-own-compute/)                     |
| All of Sectr on your own servers                | [Self-hosting](https://docs.sectr.dev/guides/self-hosting/)                             |
| Sessions, streaming and approvals over HTTP     | [API reference](https://docs.sectr.dev/reference/api/)                                  |
| `AgentApp`, adapters and tools                  | [SDK reference](https://docs.sectr.dev/reference/sdk/)                                  |
| Every command                                   | [CLI reference](https://docs.sectr.dev/reference/cli/)                                  |
| What usage data is sent, and how to turn it off | [Telemetry](https://docs.sectr.dev/reference/telemetry/)                                |

## Pricing

Cloud Sectr has a free tier, then it's usage-based. Self-hosting is free. See
[pricing](https://sectr.dev/pricing/).

## License

The platform is licensed under [Apache-2.0](./LICENSE). `sdk-python/`, `js/`,
`examples/` and `crates/sectr-cli/templates/` are licensed under MIT, so you can
copy them into your own projects. `schema/vendor/ag-ui/` keeps its upstream MIT
license.

The Sectr name and logo aren't licensed. If you distribute or host a modified
copy, please give it a different name.
