# Agent harness (coding agents on your own peer)

The peer ships a coding-agent harness: a chat loop with tools (read/write/edit files,
bash, grep, web fetch, skills, MCP, todos, scheduling) that runs **the sessions of a project
in one container of their own** (Docker, Podman or nerdctl) or **directly on the computer**, confined
to its folders by the operating system. It is a personal desktop/mobile integration and lives
**outside clusters and swarms**: those stay inference-only. The agent's LLM calls go to the
peer's own OpenAI-compatible proxy (`/v1/chat/completions`), so any model the peer can
reach (local backend or mesh) can drive an agent.

Code: `peer/src/agent_harness/`. UI: the **Agents** tab (`peer/ui/v2/agents.js`).

## Sessions and sandbox

- One container per project, see [below](#one-sandbox-per-project): `docker run -d --init` with `--cap-drop ALL` (plus the few
  caps needed by package managers), `no-new-privileges`, memory/CPU/pids limits, optional
  `--runtime` (e.g. `runsc` for gVisor), network `bridge` or `none`.
- Default image `debian:13` (`MTRXAI_AGENT_IMAGE`, or `default_image` in config), see
  [Default image](#default-image).
- `run_as_host_user`: run as the host uid:gid so files written to rw mounts keep your
  ownership.
- Tools run with `docker exec` (argv, never string-interpolated). Output is capped at 256 KB,
  commands time out after `command_timeout_secs` (300).
- Approval modes: `auto`, `ask_writes` (default: write_file/edit_file/bash/schedule_task need
  approval) and `read_only` (only read tools are offered). "Always allow" switches the
  session to `auto`.

### Projects

A project groups sessions and scheduled tasks and holds the settings that new ones start from. Projects are
saved on the peer the agents run on (`agent_projects.json` in its data folder), so the computer's dashboard
and every paired phone show the same ones. An open list updates by itself within a few seconds.

- `GET /api/client/agent/projects` returns `{projects, sessions, schedules}`; the last two are the sessions and
  tasks the user moved by hand (id to project id, `""` for none). `PUT` and `DELETE` on
  `/api/client/agent/projects/:id` change one project, and `PUT /api/client/agent/sessions/:id/project` or
  `/schedules/:id/project` with `{project}` moves a session or task. The container of a moved session stays the same.
- A paired phone can create, change and delete projects. It can only choose folders inside the allowed mount
  roots, cannot switch the protection of the computer off, and cannot change the shared container of a project.
- Up to 0.7.0 each browser kept its own projects. The dashboard hands them to the peer the first time it is
  opened after the update. With a paired computer that is not updated yet, they stay in the browser.

`projects` in `/agent/info` tells that a peer works like this.

### One sandbox per project

All container sessions of a project work in the same container: the same files, installed programs and
running servers. Each one keeps its own conversation. They also share the memory and CPU limits.

- The container starts with the settings of the project's first session. Later sessions and scheduled runs
  get its folders, image, network and ports, whatever they ask for. The dashboard sends the project's id as
  `project` (sessions and schedules).
- Sessions without a project share a container when folders, image and
  network are exactly the same. Sessions without folders and without a project have one each.
- Changing the project's folders, image, network or ports replaces the container for all its sessions:
  `PUT /api/client/agent/projects/:id/sandbox` with `{mounts, image, network, ports}`, from this computer
  only. The same happens when the user approves such a change asked for by an agent. Files in the container
  are kept unless the image changes. It is refused while another session is working.
- Two projects with exactly the same folders, image and network also share one container.
- The container is deleted with its last session.
- Containers made by earlier versions are not merged: those sessions keep theirs.
- Sessions that run directly on the computer have no container. Those of a project without folders share
  one scratch folder.

`project_sandbox` in `/agent/info` tells that a peer works like this.

### Default image

`debian:13` is the current stable Debian, supported until August 2028 and then as LTS until June 2030. Plain
Debian has almost no tools and agents usually run without root, so they could not install any. The peer
therefore adds Git, curl, a C/C++ toolchain, Python 3, Node.js 20 with npm, ripgrep, jq and a few others from
Debian's own packages, once, and keeps the result as the local image `mtrxai-agent:debian-13-…`. The first session takes a
few minutes for this and needs an Internet connection. To get newer packages, delete that image: the next
new container makes it again. Any other image is used as it is.

Settings saved by earlier versions with the former default, `node:22-bookworm`, move to the new one. Projects
and sessions that name an image keep it. For another Node.js version set, for example, `node:24-trixie`.

## Attached files

Files sent with a message (any type, up to 50 MB each) are kept in `<data_dir>/agent_uploads/<session>/`,
never in the project, and are deleted with the session.

- Host sessions read that folder directly, read-only. Container sessions get a copy in
  `/tmp/uploads/<session>`, made again when the container is replaced.
- The message tells the agent where the files are. For PDF, Word, Excel and PowerPoint files the
  dashboard also sends the text (`report.pdf.txt`), since most images have no tool to extract it.
- The latest 4 images (PNG, JPEG, WebP) are also shown to the model, resized to 1280 px. A model
  known not to see images, or that refuses them, is told so instead.
- API: `POST /api/client/agent/sessions/:id/uploads` with `{name, offset, data_b64, done}`. The first
  chunk returns `upload_id`, to repeat in the next ones; the last returns `file.name`, to list in
  `attachments: [{name}]` of the message. Keep chunks at 512 KB: calls over the device link are
  limited to 1 MB. `max_upload_bytes` in `/agent/info` tells that a peer supports this.

## Open ports

A program an agent starts, such as a web server, can be reached from the computer on the TCP and UDP ports
you choose: in the settings of a project, when you start a session without a project, or later with the
network button in the session's header. The session shows the addresses. Code: `agent_harness/ports.rs`.

| Session runs in | What a port does |
| --- | --- |
| Container | It is published (`docker run -p 127.0.0.1:<computer>:<container>`). Without it nothing in the container can be reached. Needs a session with network access. |
| The computer (Linux, macOS, or unprotected) | The agent is told to use it. Nothing is opened or closed: its programs share the computer's network, so they can listen on other ports too. |
| The computer, protected, on Windows | Not available, the session is refused: use a container. Protected agents cannot accept connections there. |

- Container ports can be reached from this computer only, not from other devices on the network or from a
  paired phone. Docker Engine before 28 does not fully keep out other devices on the same network.
- The program must listen on `0.0.0.0` inside a container, not `127.0.0.1`; the agent is told so.
- On a protected computer an agent cannot stop a server that one of its earlier commands started, and the
  server goes on when the session is deleted: stop it yourself. In a container it ends with the container.
- Only one container at a time can have a port; all sessions of its project use it. The message names the session
  that has it.
- Changing ports replaces the container: its files are kept, programs running in it stop.
- API: `ports: ["3000", "8080:3000", "5353/udp"]` (`computer:container`) when a session is created, or
  `PUT /api/client/agent/sessions/{id}/ports`, only on the computer itself. An agent can ask for ports with
  `update_session`; you approve. Scheduled tasks have none.

## Container engines

`container_engine` picks the engine: `auto` (default: Docker, then Podman, then nerdctl, first
one that answers), `docker`, `podman` or `nerdctl`. `docker_bin` (or `MTRXAI_AGENT_DOCKER_BIN`)
can name a specific CLI or full path; the plain default `docker` means "detect". Both are set in
Settings, General, "Container runtime", and also apply to the icell started from LLM servers.

Detection searches `PATH` and the standard install folders (Docker Desktop, Podman Desktop,
Rancher Desktop, Homebrew, `~/.docker/bin`, …), so a peer started before the engine was
installed, or from a shortcut with a short `PATH`, still finds it. The CLI's folder and the
engine's helper folders are prepended to the child `PATH`: old versions of
Docker Desktop have a `docker.exe` that runs `com.docker.cli.exe` from `PATH`. Since 4.32 `docker.exe`
is the real CLI. An update can leave the old one behind without its other half: it then fails with
`exec: "com.docker.cli.exe": executable file not found in %PATH%`, in a terminal too, and Docker
Desktop needs a repair. On Windows the peer also reads the current `PATH` and Docker Desktop's
folder from the registry, and tries every `docker.exe` it finds. Podman is probed with `podman info`
(so a stopped Podman machine is reported) and gets `--userns=keep-id` with `run_as_host_user`.
The result is cached and probed again when settings change, when `/info` is called, or when a
container fails to start.

## Running directly on the computer (host mode)

`execution: "host"` on a session (or `default_execution: "host"` in settings) skips the
container: tools run with the host's POSIX `sh` as the peer's user, in the session folder
(the first mount's host path, or `<data_dir>/agent_workspaces/<id>` without one, `project-<id>` in a project). On Windows
this needs Git for Windows (`usr\bin\sh.exe` is found automatically; `host_shell` overrides
it). MCP stdio servers start on the host too.

Paired devices (phones) can only start host sessions when `allow_host_for_remote` is enabled on the
desktop. Without a container engine, host mode is the default for new sessions, as long as the
computer is protected as described below.

### Protect this computer

Host sessions run as the peer's user, so without a barrier any command could edit the peer's files or
call its API and approve its own requests. `protect_computer` (Settings, Agents, "Protect this
computer") is on by default and confines every command of a host session, MCP stdio servers included.
It needs no installation, administrator rights or extra users. Code: `peer/agent-sandbox/`.

| System | What confines the command | Needs |
| --- | --- | --- |
| Linux | Landlock and seccomp | Kernel 6.7. From 5.13 files are protected and there is no network. |
| macOS | Seatbelt (`sandbox-exec`) | Nothing |
| Windows | Microsoft Execution Containers (`mxc-sdk`) | Windows 11 24H2 or later with current updates |

A confined command can use:

- the session's folders, with read-only ones enforced;
- installed programs and toolchains, read-only;
- a home and a temporary folder of its own (`<data_dir>/agent_home`), shared by all host sessions;
- the network, except the peer's own port (on Windows: except every service of this computer).

It cannot use the peer's data, the user's other files, credentials kept next to toolchains, secrets in
the peer's environment, other processes, or local sockets such as Docker's and the SSH agent's.

To switch it off:

- for everything: Settings, Agents, "Protect this computer";
- for one session: "Run in" when it is created, or the shield button in its header later
  (`PUT /api/client/agent/sessions/{id}/protection` with `{"protected": false}`);
- for a project or a scheduled task: "Run in" of the project (`unprotected` in the API).

Paired devices cannot do any of these. An agent can only ask, and the owner of the computer decides.

#### Git

Git works in confined sessions, public and private repositories, HTTPS and SSH. The agent never gets a
key, password or token: Git's conversation with the server passes through the peer, which signs in as Git
does outside (your SSH keys and agent, your credential helper). Your name, email and usual preferences
apply too. Code: `agent_harness/git_access.rs`, `peer/agent-sandbox/src/git.rs`.

- A repository that needs your sign-in needs your approval once, also in sessions that run without asking.
  The first command fails, you are asked, and the agent runs it again. Approved repositories are in
  `git_repositories` (Settings, Agents), where `github.com/me/*` allows a whole account.
- Approving a repository allows reading **and** pushing with your access.
- You must be signed in to the server already: use Git there once yourself. SSH keys with a passphrase
  must be loaded in the SSH agent.
- Only Git's own fetch and push pass. `gh`, private Git LFS files, and signed commits do not work in a
  confined session.
- On a Windows computer without Git, the peer downloads MinGit on first use (checksum verified).
- Container sessions have this too, with the same approvals. A small program runs in the container during a
  command that mentions `git` and passes Git's conversations to the peer (`agent_harness/git_container.py`).
  The image needs Python 3 and Git 2.32 or later, as the default one has. Sign-ins and SSH keys set up inside
  the container are not used by these commands, your name and email are not passed on, and sessions with network
  `none` stay without access. Git must be installed on the computer (on Windows it is downloaded if missing).

Where the system cannot confine commands, host sessions **do not start** and the message says why. The
choices are a container, or switching the protection off, which gives agents everything the user can
reach. An agent can only ask for that change; the user has to approve it.

Limits to know:

- Files the agent leaves in a session folder run without protection if you run them later: Git hooks,
  build scripts, editor tasks.
- Another service on the computer that forwards requests, such as a local HTTP proxy, could reach the
  peer for the agent on Linux and macOS.
- On Windows Git's `sh.exe` cannot start confined. The peer downloads busybox-w32 on first use (about
  1 MB from Chocolatey's package archive, checksum verified) into `<data_dir>/agent_shell`.

Microsoft's library reports usage to Microsoft in its release builds. The peer is built without that
part (`.cargo/config.toml`), and a Windows release build fails if it would be included.

## Phones (no containers)

An Android app cannot use a container engine: there is no Docker or Podman daemon on Android, the
Android Virtualization Framework is only open to preinstalled apps, and emulating a whole Linux VM
inside the app is too heavy. So on Android (and iOS) the harness never looks for one:

- Sessions always run on the device (`execution` is forced to `host`, also for projects, schedules
  and sessions saved with a container), with Android's own shell and command-line tools. There is no
  git, compiler or package manager, and Android does not let apps execute downloaded programs.
- Folders live in one dedicated place, `<data_dir>/agent_workspaces`. A mount host is a folder name
  (`my-app`) or a path inside it; missing folders are created, anything else is refused and
  `allowed_mount_roots` is ignored. A session without a folder gets a scratch one, deleted with it.
- The file tools (`read_file`, `write_file`, `grep`, ...) only accept paths inside the session's
  folders, symlinks resolved, and respect read-only ones. This is **not a sandbox**: `bash` runs with
  the app's permissions and could reach the app's other files, so keep `ask_writes` approvals.
- `web_fetch` runs inside the peer, because the phone may have no `curl`.

`/api/client/agent/info` reports `execution.container_supported: false` and `execution.workspace_root`;
the UI then hides the engine, image and network options. When the phone drives a paired desktop the
desktop's own options are shown. `MTRXAI_AGENT_CONTAINERS=off` gives any other peer this behaviour.

## Mounts (Docker syntax)

Mounts use the standard Docker `-v` form: `host:container[:ro|rw]` (`ro,z` options accepted,
Windows drive letters supported), or an object `{host, container, mode}`. Mounted with
`--mount type=bind,...[,readonly]`.

On Windows, paths copied from a WSL or Git Bash terminal work too: `/mnt/c/src` and `/c/src` stand for
`C:\src`. A folder inside WSL itself is `\\wsl.localhost\<distribution>\...`.

Refused: the Docker socket, `/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `~/.ssh`, `~/.gnupg`,
`~/.aws`, `~/.docker`, `~/.kube` and similar credential folders, the peer's own config and
session files, reserved container paths (`/`, `/etc`, `/usr`, `/tmp`, ...) and duplicate
targets. `allowed_mount_roots` restricts host paths; **remote (mobile) callers can only mount
under `allowed_mount_roots`** and get nothing if it is empty.

## Skills, instructions, MCP, todos, scheduling

- **Skills**: `SKILL.md` with `name`/`description` front matter, from `<data_dir>/skills`
  (or `skills_dir`, mounted read-only at `/skills`) plus `.agents/skills` and
  `.claude/skills` in each mount. The model sees the list and loads one with `load_skill`.
- **Instructions**: `AGENTS.md` / `CLAUDE.md` at the root of each mount go into the system
  prompt.
- **MCP**: servers are set up once in Settings, MCP servers (`mcp_servers` in config); a project uses all
  enabled ones or those it names (`mcp_servers` of the project). See [MCP.md](MCP.md). `stdio` servers run *inside the
  sandbox* (`docker exec -i`), `http` servers use Streamable HTTP (SSE, `Mcp-Session-Id`,
  protocol `2025-06-18`). Tools appear as `mcp__<server>__<tool>`; every call needs
  approval, also in `auto` sessions, unless the server is marked `trusted`.
- **todo_write**: visible task list in the UI. It belongs to one request: a new message to an idle
  session empties it, and the model is told what was left unfinished. The model is also reminded
  of the list when you write while it works and after six steps without an update. **web_fetch**: fetched from inside the sandbox
  (follows the session's network policy), HTML converted to text.
- **Scheduling**: `once`, `interval`, `daily`, `weekly` (local time). Each run starts a new
  session or posts into an existing one. Managed in the UI or by the agent with
  `schedule_task`. Stored in `agent_schedules.json`.

## User preferences

Agents remember what the user wants in a project ("answer in Italian", "never touch the lockfile") and get
it back in every later session on the same folder, also from a phone or a scheduled task.

| Tool | What it does |
| --- | --- |
| `read_preferences` | All preferences, or with `query` the closest ones, best first. No approval. |
| `save_preference` | Add one, or replace the one with `id`. Answers with the closest ones already saved, so that the agent can remove one that is contradicted. |
| `delete_preference` | Forget one. |

Saving and deleting need approval in `ask_writes` sessions and are not offered in `read_only` sessions or
when the folder is read-only. Sessions without a folder have none of these tools.

They are kept in the folder the session works in (else its first one):

- `.mtrxai/preferences.json`: the texts, which can be edited by hand (`{"preferences": [{"text": "..."}]}`
  is enough). At most 200, of 500 characters each.
- `.mtrxai/.gitignore`: keeps the folder out of commits, because preferences are personal. Empty it to
  share them with everybody who works on the repository.

A query compares words and their parts, in memory: it finds similar words, but not synonyms or other
languages. With many preferences, `preference_embeddings: true` (Settings, Agents, "Find saved preferences by
meaning"; **off by default**) compares meaning instead. It uses an embedding model on a server attached to this
peer, for example `nomic-embed-text` or `bge-m3` in Ollama, within the limits of "Where it runs" for text. The
peer downloads nothing: it picks the first such model it finds (recognised by its capabilities in Ollama,
elsewhere by its name) and keeps using it, or goes on with words when there is none or it fails. The vectors
are kept in `.mtrxai/preferences.vectors.json`, 8 bits per dimension. It is only an index: texts that changed
get a new vector at the next search, and deleting the file is harmless. The model that runs the agent never
sees vectors, only text. The answer of `read_preferences` says which of the two was used.

Up to 4000 characters of preferences go into the system prompt. When there are more, the ones closest to the
user's last message do, and the agent looks up the others with `read_preferences`.

## Memory

Besides what the user wants (preferences), agents remember what they learned, at two levels:

| Level | Who gets it | Where it is | Writing it |
| --- | --- | --- | --- |
| `project` | Every agent that works on the folder | `.mtrxai/memory.json` in the project folder, out of commits like the preferences | Needs approval in `ask_writes` sessions; not offered in `read_only` ones or when the folder is read-only |
| `agent` | Only the agent that wrote it | `<data_dir>/agent_memory/<id>.json`, closed to agents' commands | Never needs approval, also works in `read_only` sessions and without a folder |

An agent is a session: its memory survives restarts, a change of model and the shortening of a long
conversation, and is shared by the subtasks of a multi-model request. For scheduled work the agent is the
scheduled task: every run continues from what the earlier ones noted. An agent's memory is deleted with the
session, or with the scheduled task once its sessions are gone too.

The tools are `read_memory` (everything, or with `query` the closest entries), `save_memory` (adds an entry, or
replaces the one with `id`) and `delete_memory`. Sessions already at work get what others add to the project
memory at their next step. Each level holds at most 200 entries of 1000 characters. Up to
4000 characters of each go into the system prompt with the day they were written, as notes to check and not as
instructions. When there are more, the model gets the project entries closest to the request and the agent's
latest ones. Searches compare words; `preference_embeddings` does not apply here.

## Agents changing their own configuration

Agents have a built-in MCP server, `mtrxai`, to read their configuration and ask for what they miss,
for example a folder they cannot see. Its tools (`mcp__mtrxai__<tool>`) run inside the peer:

| Tool | What it does |
| --- | --- |
| `get_configuration` | Read this session, the settings, models, MCP servers, model profiles, skills, schedules, sessions or devices. No approval; secrets are never shown. |
| `add_folder`, `remove_folder` | Folders of this session (read-only unless `rw` is asked for). |
| `update_session` | Title, model, model profile, approvals, container or host, image, network, ports, MCP servers. |
| `update_settings` | Every other agent setting of the peer, including voice, camera and where data is processed. |
| `save_mcp_server`, `save_model_profile`, `save_skill` | Add or change one. |
| `update_schedule`, `start_session` | Change, pause or run a scheduled task; start another session. |
| `remove` | Delete an MCP server, profile, skill, schedule, session or pairing. |

- **Every change is approved by the user, one by one**, also in `auto` sessions, in scheduled runs (which
  wait) and after "Allow all in this session". Otherwise an agent, or a page it read, could lift its
  own limits.
- The approval shows what the peer worked out, not the model's words: the real folder behind a link, old
  and new values, warnings. It is worked out again after the approval; if it differs, nothing is done.
- A paired device can approve everything. What goes beyond its own rights (`owner_only`: the peer's
  settings, MCP servers, skills, any folder while `allowed_mount_roots` is empty) also needs its approval
  PIN, see [Approving from a paired device](#approving-from-a-paired-device). Once `allowed_mount_roots`
  is set, folders outside it are refused to everybody.
- A stored API key, variable or header is not carried over when its address or command changes.
- A container cannot get new mounts, so it is replaced. Its own files are kept (`docker commit` to
  `<container>:saved`, deleted with the session) but programs running in it stop. If the new sandbox
  cannot start, the change is undone.
- Pairing a device is not offered, because its code is a secret.
- In host mode this holds as long as [Protect this computer](#protect-this-computer) is on. Without it a
  program can edit the peer's files directly.

The user interface gets the change as `change` in the `approval_required` event, and `session_updated` when
the session changed. `self_configuration: false` (Settings, Agents) removes the tools; the server name
`mtrxai` is reserved.

## Changing the model of a session

The model shown at the top of an open session is a menu: pick another model, or a multi-model
profile, and the conversation goes on with it. Also from a paired phone.

- While the agent works, the new model takes over at its next step. A multi-model plan already under
  way is finished first, and switching between one model and a profile waits for the next message.
- The conversation shows where the model changed. Other sessions, the project and the default model
  stay as they are. A schedule that continues the same session uses the model chosen there.
- The new model reads the whole conversation again, so one that runs elsewhere receives all of it.
- When the conversation is longer than the new model's context, that model gets its latest part: old
  tool outputs are shortened first, then the oldest messages are left out. The session keeps everything,
  and a model with a larger context reads it all again.
- API: `PUT /api/client/agent/sessions/{id}/model` with `{"model": "<name>"}` or
  `{"multi_model": "<profile id>"}` (`model` is then its optional fallback). A model that is not
  available is refused. Peers that support it report `switch_model: true` in `/api/client/agent/info`.

## Stopping an agent

While the agent works, **Stop** is next to the message box (`POST /api/client/agent/sessions/{id}/cancel`).
It drops the request to the model and ends the command under way with everything that command started:
first they are asked to end, two seconds later they are killed. Programs that earlier commands left
running, such as a web server, go on. What was done until then stays, and a new message continues the
conversation. When the model runs on another peer of a cluster or swarm, that peer may still complete the
answer it was writing.

## Multi-model mode

A session can run with a **multi-model profile** instead of a single model (Agents → New
session → Mode). Each user request then goes through:

1. **Plan**: the profile's planner model (default: the session model) splits the request into
   ordered subtasks and gives each a task type and an estimated effort (`low`, `medium`, `high`).
   A simple request becomes one subtask.
2. **Route**: each subtask runs on the model of the route that matches its type and effort: exact
   effort first, then a route with "any effort", then the closest effort (the stronger tier on
   ties). Types without a route use the session model, and the subtask shows why.
3. **Re-split**: a subtask estimated `high` is sent back to the planner, which can split it into
   smaller subtasks (or keep it whole), up to `max_depth` levels.
4. **Execute**: leaves run one after another with the normal tool loop, in the same sandbox, each
   with its own transcript plus the overall request, the plan and the results of finished
   subtasks. Approvals, MCP, skills and todos work as usual.
5. **Reply**: the planner summarizes the results into the final answer (single-subtask plans reply
   directly).

The plan is a tree (`TaskNode`) published as `plan` events (full snapshot on every change) and kept
in the session file (`plans`, last 20 requests). Tool and message events of a subtask carry its
`task_id`. The UI draws the tree as a chart above the conversation: colour = status, dot = effort,
each box shows task type and model; tap a box for details, its result and "Only this task" to
filter the activity. If a subtask fails, the remaining ones are skipped and the session shows the
error; cancelling marks open nodes as cancelled.

Profiles live in `agent_harness.json` → `multi_model_profiles` and are edited in Agents →
Settings → Multi-model profiles (a template with planning / coding low / coding high / review /
research is provided):

```json
{"multi_model_profiles": [{
  "name": "Plan · code · review",
  "planner_model": "qwen3:32b",
  "max_depth": 2,
  "max_subtasks": 6,
  "routes": [
    {"task": "planning", "model": "qwen3:32b", "description": "Break down the work, design the approach"},
    {"task": "coding", "effort": "low", "model": "qwen2.5-coder:7b", "description": "Small, local code changes"},
    {"task": "coding", "effort": "high", "model": "qwen2.5-coder:32b", "description": "Large features and refactors"},
    {"task": "review", "model": "deepseek-r1:14b", "description": "Review the changes, run the tests"}
  ]
}]}
```

The `id` is derived from the name when empty. Sessions keep a snapshot of their profile but use
the current version from the config when it still exists. `POST /api/client/agent/sessions` and
schedules take `multi_model: "<profile id>"`; `/api/client/agent/info` lists the profiles, so a
paired phone can start multi-model sessions on the desktop. Every model must be reachable through
this peer's proxy (local backends or the mesh).

## Mobile to desktop (device link)

The phone drives the desktop over a **dedicated libp2p node** (own key `agent_link.key`,
protocol `/mtrxai/agent-link/1.0.0`, TCP `4021` or `MTRXAI_AGENT_LINK_PORT`), separate from
the swarm. It uses identify, ping, the relay client and DCUtR hole punching.

1. Desktop: Agents → Pair → shows a QR / `mtrxai-pair:` code (expires after 30 min if
   unused) with link peer id, addresses and a per-device secret.
2. Phone: Agents → Pair → scan or paste. The first call binds the device to the phone's
   link peer id.
3. Every request is an HMAC-SHA256 signed envelope (timestamp ±300 s, nonce replay cache)
   and only an allowlist of `/api/client/agent/*` and speech routes can be called. Config,
   pairing and device management stay local-only.

### Approving from a paired device

An approval sent by a paired device counts only if the peer that runs the agent can verify all of this:

1. **Who sends it**: the signed envelope above, from the link identity bound at pairing. The local API
   accepts the device's name only together with a proof that the verified call came through the link.
2. **What it answers**: `challenge`, a random one-time code in the `approval_required` event. It fits only
   that request, so an answer cannot be replayed or settle another request with the same call id.
3. **That it is the owner**, for `owner_only` changes: the device's **approval PIN**, set on the computer in
   Agents, Devices (off by default, one per device, at least 6 characters). The device never stores it;
   the computer keeps a salted PBKDF2 hash. After 5 wrong tries it is blocked until it is set again there.

The session records who answered (`by_device` in `approval_resolved`). Neither agents nor paired devices can
set a PIN through their tools or the link. Ordinary approvals, such as a command, need no PIN. A program running
as your user on the computer itself can still use its local API; this protects against everything else.

`POST …/sessions/:id/approvals/:call_id` takes `{approve, always, challenge, pin}`;
`PUT /api/client/agent/devices/:id/approval-pin` takes `{pin}` (`null` turns it off, local only). Both
devices need this version: an older app does not send `challenge`, so its approvals are refused.

### From another network

On the same network the devices connect directly. Everywhere else (mobile data, another Wi-Fi) they meet
at the lobby's relay, then try to open a direct connection (DCUtR). Nothing has to be configured:

- Once a device is paired, the computer looks up the lobby's bootnode (`/api/public/p2p/bootnodes`, a
  libp2p circuit relay) and keeps a reservation on it. It retries when the connection or the relay drops.
- The phone tries the relay together with the known addresses, also for computers paired before this version.
  Both devices need this version and the same lobby.
- The relay sees both devices' IP addresses and link identities and passes on data it cannot read. Without
  paired devices it is never contacted.
- Agents, Devices shows whether the computer is reachable from other networks
  (`relay` in `GET /api/client/agent/devices`: `ready`, `connecting` or `off`).

`lobby_relay: false` (Settings, Agents) turns it off. `relay_addrs` adds your own relays, as multiaddrs
ending with `/p2p/<id>`. `MTRXAI_AGENT_LINK_RELAYS` (comma separated) replaces the lobby's relay; set but
empty means no lobby relay. `MTRXAI_AGENT_LINK_ANNOUNCE` advertises a public address of the computer. On the server
the relay needs TCP port 4010 open and not proxied by Cloudflare; `MTRXAI_BOOTNODE_RELAY=0` disables it.

### Keeping the computer awake

A suspended computer cannot be reached over the device link, and its agents stop. `keep_awake` in the settings
(Agents → Devices on the computer) decides when the peer asks the system not to suspend:

| `mode` | The computer stays awake |
|---|---|
| `auto` (default) | while a session runs or waits for an approval, and for `idle_minutes` (120) after a paired device last called |
| `always` | whenever the peer is running: work can start from the phone at any time |
| `off` | never because of mtrxAI |

In `auto` the phone can also ask for a fixed time, up to 24 hours, or let the computer sleep:
`GET /api/client/agent/keep-awake` returns `{awake, reason, until, hold_until, mode, error}`, `POST` takes
`{minutes}` (0 = let it sleep; an open app counts as in use again once it does more than refresh). A time asked
for is lost when the peer restarts. Devices cannot change the mode.

Only the automatic suspend is stopped: the screen still turns off and locks. What it cannot prevent:

- Closing the lid or choosing Sleep.
- Windows laptops with Modern Standby on battery: Windows drops the request 5 minutes after its own sleep timeout.
- A peer in a container has no access to the computer's power management: change the computer's settings instead.

How: a power request on Windows (`powercfg /requests`), `caffeinate -i` on macOS, and on Linux the inhibitor of
GNOME, KDE or Xfce, or else systemd-logind (`systemd-inhibit --list`). The system releases all of them if the
peer stops or crashes. Nothing here wakes a computer that is already asleep.

## Voice (speech-to-text / text-to-speech)

OpenAI-compatible endpoints: `POST /v1/audio/transcriptions` and `POST /v1/audio/speech`
(speaches, LocalAI, whisper.cpp server, Kokoro-FastAPI, ...). Resolution order, like LLMs:

1. Local backend (`speech.stt` / `speech.tts`). With no `speech.stt.url`, speech-to-text uses the
   first attached icell with a model that understands speech: one in memory first, then one made
   for speech only (such as Qwen3-ASR), then a chat model that also listens (such as Gemma 4 E2B).
   With `MODELS_MAX=1` the icell unloads the chat model to load another one.
2. Paired remotes over the device link (`use_paired_remotes`, default on): the phone uses
   the desktop's Whisper/TTS.
3. If the user allows it for voice (off by default): `speech.remote_peers`, then members of the
   private clusters and swarms they ticked that offer STT/TTS. Network members never reach the
   harness.

A voice server on this computer or listed under LLM servers may use a self-signed certificate when
"Accept self-signed TLS on LLM servers" is on. If its address is an icell's, `api_key` and `model`
can stay empty. `GET /api/client/speech/status` tells which server and model are in use.

A cloud speech server needs its own permission. See [WHERE_IT_RUNS.md](WHERE_IT_RUNS.md).

The browser records up to 60 s with MediaRecorder and converts it to WAV (IMA ADPCM, mono), since
llama.cpp cannot read WebM or MP4. In Agents the text is sent as a message; in Chat it goes into
the message box. Replies can
be read aloud (server TTS, falling back to the browser's `speechSynthesis`). Limits: 8 MB
audio, 4000 TTS characters.

## Camera vision

The mobile app's **Camera** tab sends frames over the same device link to the paired desktop
for object detection, OCR and image questions, or to private networks the user allowed. See
[CAMERA_VISION.md](CAMERA_VISION.md).

## Files

`<data_dir>` = `MTRXAI_AGENT_DATA_DIR` or the folder of the client config.
`agent_harness.json` (0600: config, paired devices, remotes), `agent_sessions/`,
`agent_memory/`, `agent_uploads/`, `agent_schedules.json`, `agent_link.key`, `skills/`.

## Tests

- Unit: `cargo test -p peer --lib agent_harness`
- Host mode end to end (no Docker needed, unix): `cargo test -p peer-tests --test agent_harness_host`
- Protection in host mode: `cargo test -p agent-sandbox` on each system (CI: `agent-sandbox.yml`), and
  `cargo test -p peer-tests --test agent_host_protection` through the peer (Linux)
- Agents changing their configuration, on the host and in Docker when available:
  `cargo test -p peer-tests --test agent_self_config`
- Stopping an agent: `cargo test -p peer-tests --test agent_stop` (containers too where Docker is there)
- Changing the model of a session: `cargo test -p peer-tests --test agent_switch_model`
- Attached files, on the host and in Docker when available: `cargo test -p peer-tests --test agent_uploads`
- User preferences and memory, on the host and in Docker when available: `cargo test -p peer-tests --test agent_preferences`
- Keeping the computer awake, against stand-ins for GNOME and logind on a private D-Bus (Linux):
  `cargo test -p peer-tests --test agent_keep_awake`
- End to end with real Docker (skipped when Docker is unavailable):
  `cargo test -p peer-tests --test agent_harness` covers tools, ro/rw mounts, approvals,
  skills, AGENTS.md, an MCP stdio server, todos, scheduling, multi-model planning/routing, network members limited to offered tasks, and
  the device link between two processes, direct and through a relay. `--test device_link_relay` covers the
  lobby's relay without Docker.
