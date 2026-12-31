# T3 Code

How another app on the same Mac can hand work to T3 Code. Read on 31 December 2026 in the source of nightly 0.1.19-nightly.20261230.7005. None of it was tried on a running T3 Code.

## What Steno does

"Open in T3 Code" opens `t3code://new?prompt=…`, which T3 Code's [docs](https://github.com/pingdotgg/t3code/blob/v0.1.19-nightly.20261230.7005/docs/user/prompt-links.md) describe. A new thread opens with the text filled in. The owner picks the project, the model and the mode there, and sends it.

- A text can have 8,000 characters, counted in UTF-16 before it is encoded. T3 Code refuses a longer one, and also a link without a text.
- `repo` picks the newest project of a repository, by its address. A folder can't be given. T3 Code refuses the whole link when it doesn't know the host.
- The link has been there since October 2026.
- The normal app and the nightly take the same links, with the same bundle ID and the same profile. With both installed, macOS picks one. When the other one runs, T3 Code asks whether to switch, and as far as the source shows, the text is lost then.

## Starting a thread from Steno

[`t3.rs`](../../crates/steno-text/src/t3.rs) can do that through T3 Code's MCP server. Only the approval is missing:

- **Address:** `~/.t3/userdata/server-runtime.json` has the `origin` and the `pid` of the running server, and `/mcp` is behind that. The file is internal. The documented `t3 mcp url` gives the address on the internet when T3 Connect is on.
- **Approval:** OAuth with PKCE, and no secret. Register at `/oauth/mcp/register`, open `/oauth/mcp/authorize` in the browser, listen on `127.0.0.1` for the code, and trade that at `/oauth/mcp/token`. On the local page the owner pastes a code from T3 Code's settings, unless that browser is signed in there.
- **End:** after 30 days, and nothing refreshes it. `/oauth/mcp/revoke` ends it sooner, and so does the owner under Settings, Sharing & access.
- **Modes:** the owner approves up to one mode. A thread can't get more than that, and without a mode it gets the default of its project within that limit.
- **No second thread:** `t3_thread_launch` takes a `clientRequestId`. The same one gives the same thread again, also while the first try still runs. That only holds within one approval, so after a new one nobody can tell whether a lost answer started something.
