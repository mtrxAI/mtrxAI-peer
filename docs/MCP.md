# MCP servers

[MCP](https://modelcontextprotocol.io) servers give models tools, such as an issue tracker, a database or
your notes. You set them up once, in **Settings > MCP servers**, and use them in Chat and with agents.

| Where | Which servers |
| --- | --- |
| Chat | Every enabled server |
| Agents, in a project | Every enabled server, or only those chosen in the project settings |
| Agents, without a project | Every enabled server |

A project's choice applies to its new sessions and to each new session of its scheduled tasks. Phone and
computer each have their own list; agents on the computer use the computer's, also when driven from the phone.

## Adding a server

- **Web address**: Streamable HTTP, with optional headers for a token. Sign-in pages (OAuth) are not supported.
- **Program** (`stdio`): for example `npx` with its arguments. Not on phones.

You can also paste the `{"mcpServers": {…}}` text most servers document. **Test** connects and lists the tools
without saving.

## Asking first

**Ask me first** is on for a new server. Then you approve each use of its tools, whatever the approvals of
the session or project, scheduled tasks included: they wait for you. The approval offers to allow the server
for the rest of the reply (Chat) or session (agents, until the peer restarts).

With it off, the model uses the tools on its own, also in read-only sessions. Tool results are text from
outside: a page or a message could try to talk the model into something. Leave it on for servers that can
change or send things.

Changes to the switches count at once, also for sessions already open.

## Who receives what

- A server receives the arguments the model writes for it, which can contain parts of the conversation.
- Results become part of the conversation that goes to the model, wherever it runs. "Where it runs" does not
  limit MCP servers.
- Programs run in the same kind of sandbox as agents. With agents they are inside the session's sandbox and
  see its folders. In Chat they have a sandbox of their own without your folders, which is deleted about 20
  minutes after the last use: a program that keeps files there loses them.
- Headers and variables are kept in `agent_harness.json`, readable by whoever can read your files.

## API

| Call | |
| --- | --- |
| `PUT /api/client/agent/config` with `mcp_servers` | Replaces the list. `trusted: true` means "do not ask first" |
| `POST /api/client/agent/mcp/test` | Connects to the server in the body and returns its tools |
| `PUT /api/client/agent/projects/:id` with `mcp_servers` | Names to use; missing for all |
| `POST /api/client/chat` with `"mcp": true` | Streams extra NDJSON lines with an `mcp` object: `state` is `approval`, `running`, `done`, `failed`, `declined`, `unavailable` or `unsupported` |
| `POST /api/client/chat/approvals/:id` | `{"approve": true, "always": false}` |

`/api/chat` and `/v1/chat/completions` are unchanged: their clients bring their own tools.

## Tests

`cargo test -p peer-tests --test agent_mcp` and `--test web_search`.
