# Driving Claude Code, Codex and T3 Code from Rust

## Recommendation

- **Claude Code**: start the installed `claude` and exchange JSON lines with it. This is the protocol Anthropic's own SDK uses. No Node, no npm package.
- **Codex**: start the installed `codex app-server` and exchange JSON-RPC lines with it. No Node, no npm package.
- **T3 Code**: run the installed `t3 thread` command. Yes, another app can start and message a thread. Treat T3 Code as a place to hand work to, not as the live writer of drafts: this route cannot stop a run or limit it to drafts.
- **ACP**: skip it for these three. It adds a second program to install and a layer that gives Steno nothing extra here. Add it later if Steno wants many other agents.
- **Inside Steno**: one `Harness` interface with start, send, answer, stop and resume, and one event stream. Each tool is one driver behind it.

Checked on 2026-12-25 with Claude Code 2.1.356, Codex 0.179.0, `t3` 0.1.18-nightly.20261222.6640, and T3 Code source at commit `1c9f390`.

How claims are marked: **[source]** read in source. **[docs]** documented. **[tested]** run here, with no login and no model call. **[inferred]** my conclusion.

## Comparison

### Claude Code

| | JSON lines to `claude` (recommended) | Agent SDK | ACP adapter |
| --- | --- | --- | --- |
| Needs installed | `claude` | Node 18.14+, npm package, `claude` | Adapter through Node 22+ or a 226 MB Mac download, plus `claude` |
| Streaming | Yes, word by word | Yes, same data | Yes |
| Permission requests | Yes, over the same pipe | Yes, a callback | Yes |
| Read one folder, write drafts only | Yes, enforced by Claude Code's file tools | Yes, same flags | No standard field found |
| Stop | `interrupt` message | `interrupt()` | `session/cancel` |
| Continue | `--resume <id>` | `resume` option | `session/load` or `session/resume` |
| Main risk | Message shapes are only partly documented | Steno would have to ship or require Node | Extra program that updates separately |

### Codex

| | `codex app-server` (recommended) | `codex exec --json` | TypeScript SDK | ACP adapter |
| --- | --- | --- | --- | --- |
| Needs installed | `codex` | `codex` | Node 18+, npm package | npm package, `codex` 0.166+ |
| Streaming | Yes, word by word | Event lines | Events | Yes |
| Permission requests | Yes | No way to answer found | Not checked | Yes |
| Read one folder, write drafts only | Yes, enforced by the system sandbox | Yes, through a config profile | Not checked | Only by picking a profile the owner already saved |
| Stop | `turn/interrupt` | Kill the process | Not checked | `session/cancel` |
| Continue | `thread/resume` | `codex exec resume <id>` | Yes | Yes |
| Main risk | `codex --help` still labels it experimental | Too limited for a live window | Node | Extra program |

### T3 Code

| | `t3 thread` command (recommended) | MCP server at `/mcp` | App WebSocket |
| --- | --- | --- | --- |
| Needs | `t3` command, T3 Code running | T3 Code running | T3 Code running |
| Sign-in for Steno | None | One approval in T3 Code, lasts 30 days | A T3 Code access token |
| Start and message a thread | Yes | Yes | Yes |
| Streaming | No, only the finished reply | No, wait or read in steps | Yes, word by word |
| Permission requests | Cannot see or answer them | Can answer questions, not approvals | Yes |
| Choose permission mode | No, uses the project's default | Yes | Yes |
| Read one folder, write drafts only | No | No | No |
| Stop | No | Yes | Yes |
| Continue | Send to the same thread id | Same | Same |

## How T3 Code does it today

- For Claude it uses `@anthropic-ai/claude-agent-sdk` 0.3.326 [source: [package.json][t3-pkg]]. It passes the owner's own `claude` path, asks for partial messages, and adds a permission callback [source: [ClaudeAdapter.ts][t3-claude-opts]].
- For Codex it starts `codex app-server` [source: [codexLaunchArgs.ts][t3-codex-args]]. It then sends [`initialize`][t3-codex-init], [`thread/start`][t3-codex-start], [`turn/start`][t3-codex-turn] and [`turn/interrupt`][t3-codex-stop], and answers [approval requests][t3-codex-approve] [source].
- ACP is for agents without a built-in driver. Codex and Claude are [built in][t3-acp] [docs].
- Its permission modes map to each tool's own settings [source: [Codex][t3-codex-modes], [Claude][t3-claude-modes]]:

| T3 Code mode | Codex | Claude Code |
| --- | --- | --- |
| Supervised | Read-only sandbox, asks for untrusted actions | `default` |
| Auto-accept edits | Can write in the workspace, asks when needed | `acceptEdits` |
| Auto | Can write in the workspace, automatic reviewer | `auto` |
| Full access | No sandbox | `bypassPermissions` |

- For small one-shot jobs such as titles it runs [`claude -p`][t3-claude-oneshot] and [`codex exec`][t3-codex-oneshot] directly [source].
- A Mac app opened from the Dock may not see the owner's command path. T3 Code [reads it from the login shell][t3-path] [source]. Steno will need the same step [inferred].
- T3 Code now also installs both tools and [starts their sign-in][t3-claude-docs] [docs]. Steno should copy how it drives them, not that part.

The March 2026 clone is out of date on paths. Both adapters now live in `apps/server/src/orchestration-v2/Adapters/`.

## Claude Code details

**Why no SDK is needed.** The Agent SDK is [a library that runs the Claude Code binary][cc-sdk], offered for Python and TypeScript [docs]. For other languages the same page says to run the command as a subprocess. The SDK starts `claude` with JSON lines in both directions and `--permission-prompt-tool=stdio` [source: `sdk.mjs` in the [npm package][cc-npm]].

**Command that worked here** [tested]:

```sh
claude --output-format stream-json --input-format stream-json --verbose \
  --include-partial-messages --permission-prompt-tool=stdio \
  --restricted --strict-mcp-config --permission-mode default \
  --tools=Read,Glob,Grep,Write,Edit \
  --add-dir /abs/drafts --allowedTools "Edit(//abs/drafts/**)"
```

It ran in the project folder. Python stood in for Rust. `initialize`, `list_permission_rules` and `interrupt` all got valid replies, and the drafts rule was registered. No prompt was sent, so a real write is still untested.

- **Streaming**: partial messages arrive as they are written [docs: [headless][cc-headless]].
- **Permission requests**: Claude sends `can_use_tool`. Steno replies `allow`, or `deny` with a message [source: `sdk.d.ts` lines 2712 and 5239 in the [npm package][cc-npm]].
- **Folder limit**: `--restricted` removes shell commands and web fetch, ignores the project's own settings, and keeps file tools inside the working folders. It needs 2.1.248 or later [docs: [CLI reference][cc-cli]].
- **Writes**: an `Edit(path)` rule covers every built-in tool that edits files. A `Write(path)` rule matches nothing [docs: [permissions][cc-perm]]. Other writes inside the project become requests, which Steno should refuse on its own [inferred].
- **This is not a system sandbox.** Claude Code checks its own file tools. The sandbox covers shell commands only [docs: [sandboxing][cc-sandbox]]. With shell commands removed, that gap matters less [inferred].
- **Stop**: send `interrupt`. The docs mention [clients that drive this protocol directly][cc-ts] [docs]. If the process hangs, SIGTERM ends it and leaves the turn unfinished [docs: [headless][cc-headless]].
- **Continue**: keep the process open for more messages, or start it again with `--resume <id>` [docs: [headless][cc-headless]].

**Do not use `--bare`.** It never reads the owner's subscription login [`claude --help`, 2.1.356]. The docs say it [will become the default for `-p`][cc-headless] in a future release. The command above leaves out `-p`, as the SDK does.

## Codex details

**Status.** OpenAI's docs point [custom clients that need approvals and streaming][ox-sdk] to the app server [docs]. The command's own help still says "[experimental]" [tested].

- **Transport**: JSON-RPC lines over stdin and stdout, without the `jsonrpc` field. The WebSocket option is [unsupported][ox-app] [docs].
- **Types**: `codex app-server generate-json-schema --out <dir>` writes the schema for the installed version [tested]. The [crate on crates.io][codex-crate] is stuck at 0.63.0 from December 2025. Write small Rust types for the dozen messages Steno needs [inferred].
- **Streaming**: `item/agentMessage/delta`, then `turn/completed` [tested: generated schema].
- **Permission requests**: Codex asks through `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`. Answers are `accept`, `acceptForSession`, `decline` or `cancel` [docs: [approvals][ox-app]].
- **Stop**: `turn/interrupt`. The turn ends with status `interrupted` [docs: [app server][ox-app]].
- **Continue**: `thread/resume` with the thread id [docs: [app server][ox-app]].

**Folder limit.** Codex's `read-only` sandbox stops writes, but it is not limited to one folder for reads. A permission profile does both. Permission profiles are [in beta][ox-perm] [docs]. Steno can send one with `thread/start`, without editing the owner's config:

```json
{ "cwd": "/abs/project", "approvalPolicy": "on-request",
  "config": {
    "default_permissions": "steno",
    "permissions": { "steno": { "filesystem": {
      ":root": "deny", ":minimal": "read",
      "/abs/project": "read", "/abs/drafts": "write" } } } } }
```

What I tested on Linux, in a throwaway Codex home:

| Check | Result |
| --- | --- |
| Read a file in the project | Works |
| Write a file in the project | Refused |
| Write a file in drafts | Works |
| Read a neighbouring folder, or `~/.ssh` | Not visible |
| Thread start picks up the profile | Yes, also without the experimental flag |
| Owner's config says `danger-full-access` | Steno's profile still wins |

- The file checks used `codex sandbox` and `command/exec`, not a model turn.
- **Linux trap**: with `:root` denied, every command failed until Codex's own install folder was also readable. Here that was `~/.codex/packages/standalone` [tested]. macOS uses a different sandbox and is untested.
- **The docs are wrong on one point.** They describe a [`readOnly.access` setting][ox-app] with `readableRoots`. Codex 0.179.0 rejects it: "no longer supported; use permissionProfile for restricted reads" [tested, and in [source][codex-perm-src]].
- Profiles cover commands. They do not cover [MCP servers or web search][ox-perm] [docs]. Steno should turn those off per thread [inferred]. T3 Code [does so][t3-codex-oneshot] for its one-shot jobs [source].

## T3 Code details

**Can another app start or message a thread? Yes, in three ways.**

1. **The `t3 thread` command** [docs: [host scripts][t3-outside]]:
   ```sh
   t3 thread start /abs/project - --title "Spec from call" --json < prompt.md
   t3 thread send <thread-id> - --wait --json < follow-up.md
   t3 thread show <thread-id> --json
   ```
   - It finds the running server and makes its own short-lived sign-in, which it removes afterwards [source: [thread.ts][t3-thread]]. Steno never sees a token.
   - `--wait` prints the reply. It exits 1 on failure and 2 when the thread waits for the owner [docs].
   - The server must be running, and the folder must belong to a T3 Code project [tested: `--help`, and [source][t3-thread]].
   - The desktop app [bundles `t3`][t3-install] and sets it up on first launch [docs].
2. **The MCP server** [docs: [outside agents][t3-outside]]. It adds a permission mode at launch and a stop tool. The owner approves Steno once in T3 Code. It can answer an agent's questions but [cannot approve a permission request][t3-pending] [source].
3. **The WebSocket its own apps use.** It has [word-by-word text][t3-stream] and [approval answers][t3-respond] [source]. I found no docs that offer it to other apps, so treat it as internal [inferred].

**Limits that matter for Steno**

- `t3 thread start` has no permission option. New threads use the project's default [source: [thread.ts][t3-thread]]. T3 Code ships with [Full access][t3-modes] as that default [docs].
- No T3 Code mode limits reads to one folder or writes to a drafts folder. T3 Code says projects are [not filesystem sandboxes][t3-auth] [docs].
- So a thread fits an action the owner clicks, such as "Send to T3 Code". It does not fit an agent that may only write drafts [inferred].

## ACP details

- The Rust crate is [`agent-client-protocol`][acp-crate] 5.10.0, Apache-2.0, from the [official repository][acp-rust]. This confirms the earlier finding.
- ACP v1 covers streaming and permission requests ([prompt turn][acp-turn]), cancelling (same page), and loading or resuming a session ([session setup][acp-session]) [docs]. v2 is still a preview.
- Neither Claude Code nor Codex showed an ACP option in its help here [tested]. Both need an adapter.
- [`claude-agent-acp`][acp-claude] runs on top of the Agent SDK. It needs Node 22+, or a standalone download with its own copy of Claude. The Mac version is 226 MB. It can use the installed `claude` instead [docs].
- [`codex-acp`][acp-codex] starts the Codex app server, as the earlier finding said. It includes its own Codex but can use the installed one [docs]. Its latest release has no standalone Mac download [checked through the GitHub API].
- ACP's [file methods][acp-fs] are optional calls into the client, not a limit on what the agent can read [docs]. The folder rules would still be specific to each tool [inferred].

## One shared shape inside Steno

A sketch, not a final design [inferred]:

```rust
struct RunRequest {
    prompt: String,
    project: PathBuf,           // read only
    drafts: PathBuf,            // the only writable folder
    resume: Option<SessionId>,  // the tool's own id
    model: Option<String>,
}

enum HarnessEvent {
    Started { session: SessionId },
    Text(String),               // a streamed piece
    Activity(String),           // "Reading auth.rs"
    Permission(PermissionRequest),
    Finished { text: String },
    Stopped,
    Failed(HarnessError),       // not installed, not signed in, usage limit, other
}

trait Harness {
    fn capabilities(&self) -> Capabilities; // streams, asks, stops, limits_files
    async fn start(&self, request: RunRequest) -> Result<Run>;
}
// Run: an event stream, plus send(text), answer(id, decision), stop()
```

- **Capabilities stay honest.** T3 Code reports no streaming, no stop and no file limits, and the UI follows that. T3 Code uses [the same rule][t3-providers] for its own drivers [docs].
- **Steno saves the tool's session id** with the Artifact, so a last pass after the Call can continue the same conversation.
- **Drafts live outside the project**, in a folder Steno owns. "Save to repo" is a copy that Steno makes after a click.
- **The transcript goes in as a file.** Put it in the drafts folder or a third read-only folder, and send only a short prompt. Long Calls then don't have to fit in one message.
- **One long-lived process per tool or per run**: Codex serves many threads from one process. Claude Code runs one process per conversation.

## Open questions

1. **Should Steno sign in to T3 Code's MCP server?** That is the only documented route that can stop a T3 thread or start it in Supervised mode. It means Steno stores a T3 Code token. It is not a subscription token, but "Steno never logs in to anything" rules it out as written.
2. **Does a real run respect the limits?** Both tools need one short live run on a Mac: read the project, write a draft, try to write to the project, stop, then resume. It uses a little quota.
3. **Does the Codex profile need its install folder on macOS too?** Linux does.
4. **Does `--restricted` still load the project's `CLAUDE.md`?** The docs I read don't say. It affects whether project instructions shape the document.
5. **How do Artifacts such as PDFs get made?** With shell commands removed, Claude Code can write text files only. Steno may need to turn text into PDF itself.
6. **Which versions does Steno support?** Both protocols change often. Checking the version at startup and testing against recorded sessions would catch breaks.

[t3-pkg]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/package.json#L37
[t3-claude-opts]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.ts#L3143-L3187
[t3-claude-modes]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.ts#L4372-L4419
[t3-codex-args]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/provider/codexLaunchArgs.ts#L27
[t3-codex-modes]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L858-L906
[t3-codex-init]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L2756
[t3-codex-start]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L10277
[t3-codex-turn]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L9703
[t3-codex-stop]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L8556
[t3-codex-approve]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L7525-L7681
[t3-claude-oneshot]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/textGeneration/ClaudeTextGeneration.ts#L339-L371
[t3-codex-oneshot]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/textGeneration/CodexTextGeneration.ts#L359-L393
[t3-path]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/os-jank.ts#L243
[t3-acp]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/user/providers-acp.md
[t3-claude-docs]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/user/providers-claude.md
[t3-outside]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/user/outside-agents.md
[t3-install]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/user/install.md
[t3-modes]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/user/permission-modes.md
[t3-auth]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/internals/04_environment-auth.md
[t3-providers]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/docs/internals/03_providers.md
[t3-thread]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/cli/thread.ts#L276-L325
[t3-pending]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/apps/server/src/mcp/toolkits/thread/tools.ts#L162
[t3-stream]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/packages/contracts/src/orchestrationV2.ts#L4874
[t3-respond]: https://github.com/pingdotgg/t3code/blob/1c9f39076807faa9f3da85390af4cc934f370198/packages/contracts/src/orchestrationV2.ts#L4118
[cc-sdk]: https://code.claude.com/docs/en/agent-sdk/overview
[cc-ts]: https://code.claude.com/docs/en/agent-sdk/typescript
[cc-npm]: https://www.npmjs.com/package/@anthropic-ai/claude-agent-sdk/v/0.3.326
[cc-headless]: https://code.claude.com/docs/en/headless
[cc-cli]: https://code.claude.com/docs/en/cli-reference
[cc-perm]: https://code.claude.com/docs/en/permissions
[cc-sandbox]: https://code.claude.com/docs/en/sandboxing
[ox-app]: https://learn.chatgpt.com/docs/app-server
[ox-sdk]: https://learn.chatgpt.com/docs/codex-sdk
[ox-perm]: https://learn.chatgpt.com/docs/permissions
[codex-crate]: https://crates.io/crates/codex-app-server-protocol
[codex-perm-src]: https://github.com/openai/codex/blob/f8cc658d4616a071489aa0d2d67a04b57cb20412/codex-rs/app-server-protocol/src/protocol/v2/permissions.rs
[acp-crate]: https://crates.io/crates/agent-client-protocol
[acp-rust]: https://github.com/agentclientprotocol/rust-sdk
[acp-turn]: https://agentclientprotocol.com/protocol/v1/prompt-turn
[acp-session]: https://agentclientprotocol.com/protocol/v1/session-setup
[acp-fs]: https://agentclientprotocol.com/protocol/v1/file-system
[acp-claude]: https://github.com/agentclientprotocol/claude-agent-acp
[acp-codex]: https://github.com/agentclientprotocol/codex-acp
