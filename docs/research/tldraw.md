# Whiteboards in the owner's own tldraw

**Partly, and not yet.** Steno can create a board in the owner's tldraw, but it can only draw on it while the owner has that board open in a browser tab. According to tldraw's own notes, tldraw must also approve Steno before anybody can sign in with it. tldraw logs the text of every call together with the user's id. So ask tldraw first, and build after that.

Tried on 31 December 2026 with one test board that was never opened. **Not tried:** a successful `apply_ops`, a read of shapes, and `exec`, because those need a browser tab or a view. What is said about them comes from [tldraw's source](https://github.com/tldraw/tldraw/tree/4ef85f2787670b6eaaf5e4f94786dac1bac9bd93) of 11 December, marked (source). The server can be newer.

## 1. The tools

The server gives the exact schemas to whoever signs in. Times are seconds, measured in Claude Code.

| Tool | Answers | Middle / slowest (calls) | Board closed? |
| --- | --- | --- | --- |
| `create_board` | id, address, workspace | 0.32 (1) | works |
| `get_board_info` | name, pages, `hasContent`, people | 0.17 / 0.20 (5) | works |
| `create_page` | page id, all pages | 0.20 / 0.21 (6) | works |
| `delete_page` | the same | 0.17 / 0.20 (6) | works |
| `create_image_upload` | one-time address, 10 minutes, 10 MB | 0.13 / 0.15 (5) | works |
| `add_image` | shape id, place, size | 0.35 / 8.22 (6) | works |
| `apply_ops` | per op: ok, shape ids, message, what was adjusted (source) | refusal 0.24 / 0.34 (5) | **refused** |
| `get_page_info` | clusters of shapes (source) | refusal 0.13 / 0.16 (5) | **refused** |
| `get_cluster_info` | every shape in them (source) | refusal 0.28 (1) | **refused** |

`create_board` ran once because only one board was allowed. The upload itself took 0.60 to 0.87 s.

Errors are sentences for a model, without a code. An unknown board and one without access give the same sentence. Other refusals of `apply_ops` are: another page in view, the owner is dragging, tab suspended, view only, invalid ops ([source](https://github.com/tldraw/tldraw/blob/4ef85f2787670b6eaaf5e4f94786dac1bac9bd93/apps/dotcom/sync-worker/src/routes/tla/mcpTabRender.ts)).

## 2. Does the board have to be open?

Yes. `apply_ops`: "works only through a tldraw.com browser tab, and this board has none open". The tab does the drawing.

A background tab is unclear. The tool says that the tab must be the active one, but a [change of 23 November](https://github.com/tldraw/tldraw/pull/11469) lets hidden tabs draw.

Only images, pages and comments work on a closed board. A board's sync connection also accepts an MCP sign-in, with write access and no tab (source). It is undocumented, so use it only if tldraw agrees.

## 3. What fits (source)

| Steno | `apply_ops` | Lost |
| --- | --- | --- |
| box, ellipse, diamond | `add` | a box grows to fit its text |
| text | `add`, kind `label` | own font sizes: four sizes only |
| attached arrow | `connect` | where it attaches; a short arrow's text becomes a separate label |
| line | `path` | |
| freehand | `path`, 256 points | pressure; becomes a line |
| group | none | an empty box can stand in, but doesn't move its contents |
| image | `add_image` | |
| color | 13 names | nothing: Steno's eight are among them |
| position, delete | `place`, `remove` | locked shapes refuse |
| undo | none | one batch is one undo for the owner; Steno sends the opposite |

Steno chooses the ids (letters, digits, `:`, `_`, `-`). `get_cluster_info` gives them back, so Steno finds its own things. Image ids come from tldraw.

## 4. Two writers, repeats and breaks

- **Together:** batches run one at a time in the owner's tab, and tldraw syncs the rest. No call says "only if nothing changed", so Steno can overwrite an edit made since its last read.
- **Twice:** with the same `batchKey`, a batch runs once (source). Without one, a known id gives an error and a shape without an id appears twice. Tried: `add_image` with the same upload gave the same image, and `create_page` made two pages.
- **Halfway:** a failed op is rolled back and the others stay. After a timeout tldraw says the batch "may or may not have applied"; send it again with the same key (source).
- **What the owner changed:** there is no cheap way. `get_board_info` has no version or time. Steno has to read the page, two calls or more, and compare.

## 5. `exec`

It runs JavaScript against tldraw's whole editor, inside a view that the chat app shows. Steno would have to host that web view. It doesn't need `exec`: only groups and freehand would gain.

## 6. Signing in

Steno would publish this, over HTTPS, at an address with a path that never changes. `client_id` must be exactly that address ([Clerk](https://clerk.com/docs/guides/configure/auth-strategies/oauth/client-id-metadata-documents), [MCP](https://modelcontextprotocol.io/specification/draft/basic/authorization/client-registration)):

```json
{
  "client_id": "https://DOMAIN/oauth/steno.json",
  "client_name": "Steno",
  "client_uri": "https://DOMAIN",
  "redirect_uris": ["http://127.0.0.1/callback"],
  "grant_types": ["authorization_code", "refresh_token"],
  "response_types": ["code"],
  "application_type": "native",
  "token_endpoint_auth_method": "none"
}
```

- **Redirect:** Steno listens on `http://127.0.0.1:<any port>/callback`. Clerk's page asks for an exact match, but [tldraw's notes](https://github.com/tldraw/tldraw/blob/4ef85f2787670b6eaaf5e4f94786dac1bac9bd93/apps/dotcom/mcp-server-auth.md) say that one entry without a port covers every port, and Claude Code's document works that way. I found nothing on `steno://` addresses.
- **Approval:** the same notes say that only clients tldraw registered beforehand may connect. The [setup page](https://mcp.tldraw.com/) offers the server to "anything else". Only a try with a published document settles it.
- **Device flow:** it needs an application that tldraw registers, with that flow [turned on](https://clerk.com/docs/guides/configure/auth-strategies/oauth/device-authorization-grant). An unknown client got `invalid_client`.
- **Tokens:** by [Clerk's defaults](https://clerk.com/docs/guides/configure/auth-strategies/oauth/how-clerk-implements-oauth) access lasts a day, and each refresh token works once. So one place in Steno refreshes, and saves the new token in the Keychain before using it.

## 7. Limits, price and terms

- **Limits** per account per minute (source): 90 for drawing, reading, images, pages and comments together; 60 for `get_board_info`; 10 new boards. A batch has at most 1,000 ops, a text 5,000 characters.
- **Price:** no call asked for a paid plan, and I found no paid tldraw.com plan. The [terms](https://www.tldraw.com/tos.html) allow for paid features later.
- **Terms:** I found no rule about apps using the MCP server. Section 1.3 allows only what is "expressly permitted", and 3.2 asks permission to use tldraw's name or logo with a product. Ask. The SDK licence only matters if Steno contains tldraw's editor.

## 8. Private details

| Design | What tldraw gets |
| --- | --- |
| Board on this Mac | nothing |
| Copy and paste by the owner | the real text of what they paste |
| Over MCP | everything drawn, in the board and in tldraw's log |

The log holds the user id and up to 15,000 bytes of each call, [on purpose since 3 December](https://github.com/tldraw/tldraw/pull/11724). It covers refused calls too.

So every text and the board's name pass `steno-redact` first, and the owner sees "[person 1]" in tldraw. Names are not hidden by default, so they go there unless the owner turns that on.

## The design

- **Setting:** "New whiteboards: On This Mac / In your tldraw". The second starts the sign-in. Existing boards stay where they are.
- **Start of a Call:** `create_board`, and the Call window shows "Open in tldraw". Steno draws nothing until the owner has opened it.
- **During:** Steno keeps a working copy as a normal `Board`. Before each turn of the model it reads the page and takes what differs as a step of the owner, so today's rules hold: what the owner removed stays away. The model's step becomes one batch, saved with its `batchKey` before it goes out.
- **No connection or no tab:** the Call window says which. The working copy goes on, and Steno sends the difference when the board is back.
- **End:** one last pass and one last read. If the tab is closed, the rest waits. Once everything has landed, the working copy goes away and the link stays.

**Used again:** `Board`, `Step`, `Sketch` and `Agent::ByItself` unchanged. New is one crate, `steno-tldraw`, with two pure translations (step to ops, read page to drawing) and a small client. Groups become a box behind their contents.

**Tests without tldraw:** the translations with fixed examples. The client against a small fake server that refuses without a tab, breaks off after applying, repeats a `batchKey` and limits calls. A saved copy of the schemas shows when they change.

**Why not let Claude Code or Codex draw, which can already sign in?** It needs the same open tab and ends up in the same log.
It also makes a second tool and a slower extra model turn a requirement for a whiteboard.

## What the owner decides or does

1. Ask tldraw: will you approve Steno, may an app use the server like this, and can it draw without an open tab?
2. Is "keep the board open in a browser" acceptable? If not, stop here until tldraw changes it.
3. Is tldraw's log of the drawn text acceptable?
4. May Steno keep a working copy during the Call? Issue 81 says the board lives "nowhere else", but working offline needs one.
5. Choose the domain for the document. Its address can't change later.

**Until then:** copying a board in Steno and pasting it in tldraw should work today, because Steno copies in Excalidraw's format and tldraw reads that (source, not tried). Group frames get lost.
