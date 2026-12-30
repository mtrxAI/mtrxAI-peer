# Internet search in Chat

In the Chat page the model can search the internet. It decides when to; the reply shows each search
and the pages found. On by default; switch it off in Settings, General, **Internet search**
(`web_search_enabled` in `client_config.json`). Code: `peer/src/web_search.rs`, and `peer/src/chat_tools.rs` for the tool loop.

## Who receives what

Searches go to [Exa](https://exa.ai) through its hosted MCP server (`https://mcp.exa.ai/mcp`), straight
from this peer, also when the model runs on another peer.

- Exa receives the search words, which the model writes from the conversation, and this peer's IP
  address. It does not receive the rest of the chat. The model is told to leave personal details out,
  but nothing enforces it.
- Exa's [privacy policy](https://exa.ai/privacy-policy) says queries are used to improve its products,
  including training models.
- The search results become part of the conversation that goes to the model, wherever it runs.
- With cloud services off for text in [Where it runs](WHERE_IT_RUNS.md), no search is made.

## Cost

No account or key is needed, within a daily limit that Exa does not publish. Past it, the chat says so
and the model answers without searching. An own Exa key, set in the same place, moves searches to that
Exa plan. The key is stored encrypted, like the keys of LLM servers.

## How it works

- `POST /api/client/chat` with `"web_search": true` and streaming adds a `web_search` tool, runs up to
  3 rounds of searches, then streams the answer. Extra NDJSON lines carry a `web_search` object with
  `state`: `searching`, `done` (with `sources`), `failed` (with `error`) or `unsupported`.
- `/api/chat`, `/v1/chat/completions` and the classic dashboard are unchanged. Agents have their own tools.
- A model or server without tool support answers without searching, and the page says so.
- Results are untrusted web text. The model is told not to follow instructions in them. Its only other
  tools here are those of your [MCP servers](MCP.md), which ask you first unless you turned that off.
- `web_search_url` in `client_config.json` points to another MCP server that has a compatible
  `web_search_exa` tool.

## Tests

`cargo test -p peer --lib web_search` and `cargo test -p peer-tests --test web_search` (mock LLM servers
and a mock of Exa).
