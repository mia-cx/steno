# Discord audio per Speaker through Textile
Researched 2026-12-25 for Steno issue 7. Nothing was run, and no live Textile or Discord endpoint was called.

## Answer
- **It fits.** Textile's voice socket already sends each person's audio as separate packets, tagged with their Discord user ID. Steno needs a Textile sign-in, a few calls and one WebSocket.
- **Not proven or public yet.** Receiving has only been tested against a fake Discord. The code runs on staging, not production.
- **Bot token:** today Steno must hold it and send it with every call. Textile issue 128 removes that, but it is still open.
- **Codec:** ask for Opus. About 69 kbit/s per talking Speaker, against 261 for 16 kHz PCM.
- **Owner's voice:** transcribe the Discord copy, not the mic.
- **Six people:** one loaded model is enough if Steno transcribes finished turns from a queue.
- **Blocks recording other people:** the notice says nothing about keeping transcripts or audio.
- **Most useful small change:** add the sequence number, timestamp and arrival time to each packet.

## How to read this
**[S]** read in source. **[D]** documented. **[I]** inferred. Numbers after a name are lines. Textile files are at `origin/main` commit `6e8e1ad`:
- In `packages/bot-host/src/`: voice = `voice.ts`, tools = `voice-tools.ts`, consent = `consent.ts`, runtimes = `runtimes.ts`.
- socket = `apps/server/src/voice.ts`, central = `apps/auth/src/central.ts`, login = `packages/login/src/index.ts`, client = `scripts/client.mjs`, doc = `apps/docs/content/voice.md`.
- djs = `dist/index.js` of the installed `@discordjs/voice` 0.19.2. `voice-receive.md` and `dave-voice-node.md` are the earlier research, on their own branches.

## From "owner picks a channel" to "audio arrives"
Once: the owner signs in to Textile in the browser, pastes the bot's token into Steno (until issue 128 ships), and invites the bot to the server. Steno keeps both credentials in the macOS Keychain. Then, for each Call:
1. Steno lists servers (`list_my_guilds`) and channels (`list_guild_channels`). The owner picks one.
2. Steno calls `discord_voice_join` with `guildId`, `channelId` and `receive: true`.
3. The bot joins deafened, posts the notice, then undeafens. The result says `receiving: true`, or gives a `reason` (voice:522-550) [S].
4. Steno opens `wss://<host>/voice?guild_id=<id>&codec=opus` with the same headers.
5. Textile sends a `join` event for each person already there who has not opted out (voice:434-458, 505-509) [S].
6. Steno looks up each name, then opens a Source for each Speaker.
7. Audio arrives as binary messages: 8 bytes of user ID, big-endian, then one Opus packet (voice:149-151) [S].
8. When the Call ends, Steno calls `discord_voice_leave`. Closing the socket alone leaves the bot in the channel (doc:78-79) [D].

Steno must never send anything but WebSocket pings on this socket. Binary messages would play in the channel, and text closes it (voice:723-728) [S].

## 1. Signing in
**How it works**
- It is OAuth in the browser with a local callback: register, authorize with PKCE, then trade the code for tokens. `scripts/login.mjs:133-183` is a complete example without dependencies [S].
- Callbacks must be `https`, or `http` on the local machine. A `steno://` link is refused (login:217-229) [S].
- The callback must match the registered one exactly, port included (login:619) [S]. So register again at each sign-in, as `login.mjs` does.
- Register as "Steno". That name appears on the consent page and on the dashboard, where the owner can revoke it [S].
- The Discord account must be on Textile's allowlist (login:751) [S].

**Staying signed in**
- Access lasts up to 7 days. A refresh token dies after 30 unused days (login:24-27, 533-546) [S].
- Each refresh replaces both tokens, and Discord rejects a reused one. Refresh one at a time and save before using the result. `client:88-134` shows this, starting a day early [S].
- If Steno crashes between the refresh and the save, the owner must sign in again [I]. Never share the `login.json` used by coding agents. Steno needs its own sign-in [I].

**What the voice socket needs**
- `Authorization: Bearer <access token>` and `X-Discord-Bot-Token` (central:291-309, 413-418) [S]. A native app can set both headers.
- Both are checked when the socket opens. After that only a revoked grant closes it, checked once a minute (socket:86-98) [S]. An access token that expires mid-Call does not end the Call [I].
- Staging also needs a Cloudflare Access service token on each request (client:17-31) [S].

**After issue 128** (open, no pull request found)
- The owner registers a bot once on Textile, picks which bots Steno may use while signing in, and Steno sends only a bot ID [D].
- The issue does not say how the voice socket names the bot, and lists no call for "which bots may I use". Steno needs both.

## 2. Setup calls
All are `tools/call` messages to `POST /mcp`. No session is needed (`README.md:71-73`) [D]. Read `structuredContent.data`: the text copy is cut at 25,000 characters (`packages/core/src/mcp/result.ts:5,47-70`) [S].

| Need | Call |
|---|---|
| Owner's bots | None. The dashboard has a list, but only the website can reach it (`apps/auth/src/dashboard.ts:1-6`) [S] |
| Which bot this token is | `discord_api_read` with `get_my_user` |
| Servers | `discord_api_read` with `list_my_guilds` |
| Channels | `discord_api_read` with `list_guild_channels`. Keep type 2 (voice). Leave type 13 (stage) until tested |
| Channel the owner is in now | `discord_api_read` with `get_voice_state` and the owner's user ID. Good for preselecting it |
| Join, leave | `discord_voice_join`, `discord_voice_leave` (tools:22-85) |

- All these reads are in Textile's catalog as bot reads (`packages/discord-catalog/src/generated/index.ts:11`) [S].
- **Invite:** Textile has no call for it. Steno opens `https://discord.com/oauth2/authorize?client_id=<bot ID>&scope=bot&permissions=3148800` [I]. That number is View Channel, Send Messages, Connect and Speak, from Discord's permission table [D].
- **Trap:** if the bot's application has an Interactions Endpoint URL, receiving is refused (consent:139-155) [S]. Show the returned `reason`.
- The first join may wait up to 15 seconds for the bot to come online (voice:358-379) [S].

## 3. Audio
| | Opus | PCM, 16 kHz mono |
|---|---:|---:|
| Per talking Speaker | 69 kbit/s at 64 kbit/s audio, 101 at 96 | 261 kbit/s |
| Six talking at once | 0.4 Mbit/s | 1.6 Mbit/s |
| One hour of speech on disk | 29 MB, or 43 MB | 115 MB |
| Time until Textile drops audio for a slow reader, one Speaker | about 2 minutes | about 32 seconds |

These are my sums [I]. They include the ID and WebSocket header, not TLS. Discord's default channel rate is 64 kbit/s and normal servers can go to 96 [D]. The drop limit is 1 MiB (voice:39-40, 142) [S].

**Choose Opus.**
- It is Discord's own audio, passed on unchanged (voice:132) [S]. Steno can decode it straight to 16 kHz mono, and again later at full quality. Stored as it arrives, it keeps 30 days small [I].
- With PCM, Textile decodes and Steno loses the chance to hide lost packets itself [I].
- Discord sends nothing while someone is silent, apart from about five short silence frames at the end [D]. So size follows speech, not Call length.
- Read each packet's length from its own header. Do not assume 20 ms [I].

## 4. Names
- The socket carries only user IDs. Call `get_guild_member` once per ID and keep the result for the Call.
- Name: `nick`, then `user.global_name`, then `user.username` [I].
- Avatar: the server avatar, then the user avatar, then Discord's default. The URL patterns are in Discord's reference [D].
- Save the name with the transcript, because people rename themselves [I].
- `user.bot` marks bots. Do not transcribe music bots by default [I]. Textile hides only its own bot (voice:491) [S].
- **Already in the channel:** they arrive as normal `join` events. Someone Discord did not list is added when they first speak (voice:622-631) [S].
- **`leave` can mean five things:** the person left, opted out, the bot was moved, Discord switched voice server, or Textile lost its opt-out feed (voice:434-446, 646-650, 748-751; runtimes:1123-1125) [S].
- So never delete a Speaker on `leave`. Mark them absent and continue the same Speaker on the next `join`.
- **Who is the owner?** The sign-in result holds no user ID (login:534-548) [S]. Ask "Which one is you?" once and remember it.

## 5. Time
**What Steno can do today**
- Everyone shares one ordered socket, so their relative order is right. Stamp each packet on arrival with the same host clock the mic uses.
- Start a run at `speaking: true`, which Textile sends before that run's first packet. `speaking: false` comes 100 ms after the last one (djs:1958-1998, 2119-2140) [S].
- Inside a run, place packets by counting their audio length, not by arrival time. That removes network jitter [I].
- Between runs, the silence is the time from the last packet to the next run's first packet, minus one packet [I].
- If a whole run arrives in a burst, it was late, not fast. Keep its length and place it by the lowest delay seen recently [I].
- If arrival runs ahead of the counted audio for a while, packets were lost. Insert silence there [I].

**What cannot be fixed today**
- A single lost packet, or two swapped ones, cannot be seen (doc:58-61) [D]. Runs can shrink by 20 ms per loss.
- Encryption keys change when someone joins or leaves, so expect short loss then. If the library has to restart its encryption session, another 5 to 24 packets may fail, up to half a second (`voice-receive.md:71`) [D].
- A new Speaker's first packets may be dropped until Discord names their stream (doc:58-60) [D].
- Mic and Discord differ by the network delay. Matching the owner's speech in both would measure it [I].

**The change that helps most:** put the sequence number, 48 kHz timestamp, stream ID (SSRC) and Textile's arrival time before each packet, 18 more bytes.
- The published library throws these away. Its unreleased version keeps the sequence number (`dave-voice-node.md:47`) [D]. npm still lists 0.19.2 as latest today.
- Textile need not wait. It already wraps the library's `onWsPacket` (voice:618-628). `onUdpMessage` is attached the same way (djs:2335-2340), so the packet header can be read there [S for the hooks, I for the fix].
- Craig, a long-running Discord recorder, keeps both the packet timestamp and its own arrival time. It reorders through a 16-packet buffer ([recording.ts][craig], `onData`) [S].

## 6. The notice and opt-out
- **On opt-out, Steno sees a plain `leave`** and the audio stops. It cannot tell this from someone leaving. An undo looks like a `join` [S].
- Opt-out only affects what comes next. Textile does not tell Steno to delete what it already has [S].
- **The text does not fit.** It says: "I'm relaying voice in this channel to an AI agent." (consent:27) [S]. It does not mention recording, 30 days of audio, or transcripts that stay.
- Textile's privacy page says Textile itself never stores audio. That stays true, but it does not cover Steno [S].
- The notice is posted once per joined session. People who arrive later see it only if they open the channel's chat [I].
- Draft for the owner to edit: "I'm recording and transcribing this channel for {owner}. Audio is deleted after 30 days. Transcripts are kept."
- Textile should own the wording and let the app choose "relay" or "record", so an agent cannot post any text it likes [I].
- **Do not also record the Discord app** in a bot Call. That mix includes people who opted out. A mic near loudspeakers has the same problem [I].
- Discord's terms ask for a privacy policy, and for deletion on request and when data is no longer needed (`voice-receive.md:96-99`) [D]. Consent law was not researched.

## 7. Failures
**Keep the Call separate from the socket.** A dropped socket leaves a marked gap. Only the owner ends the Call.

| What Steno sees | Meaning | What to do |
|---|---|---|
| 1000 | Bot left or was kicked, or Discord's link stayed down 5 to 15 s (voice:299-307, 655) | Show it and offer Rejoin. Do not fight a moderator |
| 1001 | Bot offline, or server restart | Join again with waits of 1, 2, 5, 10, then 30 s. Posts a new notice |
| 1003, 1007, 1009 | Steno sent something wrong | A bug. Reconnect once and log it |
| 1008 | Steno was revoked | Ask the owner to sign in |
| 4000 | Another socket took over this server | Stop, unless Steno opened it. Otherwise two apps keep stealing it |
| 1006, or no close code | Network loss, or a proxy restart | Reopen the socket only. The bot is still there and no new notice is posted |
| Everyone leaves, socket stays open | Bot moved, opt-out feed down, or an empty channel | Read `get_self_voice_state`. If the channel changed, ask before following |

Close codes are from doc:63-76 and voice:48-59 [S]. The actions are my advice [I].
- **Refused before opening:** 400 bad query. 401 refresh the login. 403 bad bot token or account not allowed. 409 join first. 429, 502 or 503 wait, using `Retry-After` when given (socket:100-127, central:413-460) [S].
- Textile keeps no audio while the socket is down (voice:438-446) [S]. That gap cannot be filled later.
- Joining the same channel again is safe and posts no second notice while the bot is still receiving (voice:526) [S].
- Cloudflare closes quiet sockets and may restart servers ([docs][cf]) [D]. Textile sends no pings [S]. Steno should ping every 20 to 30 seconds and reconnect if no answer comes [I].
- If Steno crashes, the bot stays in the channel undeafened. On the next start, rejoin the Call or leave.

## 8. The owner's own voice
**Use the Discord copy. Do not transcribe the mic in a Discord server Call.** Transcribing both would write every sentence twice. This section is my advice [I] unless marked.

| | Discord copy | Mic |
|---|---|---|
| Mute in Discord | Respected | Ignored, so private remarks land in the transcript |
| Other voices from loudspeakers | Mostly removed by Discord | Needs echo removal |
| Built-in Mac mic going quiet | Not affected [I] | Known risk (`capture.md`, section 6) |
| Talk during the Call | Clean if the owner mutes Discord | Dictation lands in the transcript |
| Sound quality | Compressed, fine for speech models | Better |
| Network loss | Lost | Kept |

- **Talk** opens the mic itself. If the owner is not muted, the others hear the dictation, so it belongs in the transcript. If muted, it stays out.
- **Use the mic instead** when the owner opted out of the bot, or for people in the room with the owner.
- **During a dropped socket** the mic could cover the owner's side. Steno cannot see Discord's mute then, so this is an owner choice. I would leave it off.
- Discord direct and group calls cannot use this path, since every join needs a server ID (tools:42-44) [S]. They need app recording.

## 9. How many Speakers and channels
- Textile allows one voice channel and one socket per server for each bot (voice:204-221, 330) [S]. Two channels in one server need two bots. I found no Speaker limit in Textile, and no load test.

**A call with six people** (my advice [I] unless marked)
- One live stream each means six loaded copies. For Nemotron Unified that is six times 740 MB, about 4.4 GB, unless copies share memory (`speech-models.md`) [I].
- **Better: transcribe turns.** Collect each Speaker's packets, cut at a pause, and put the turn in one queue for one recorded-speech model.
- Parakeet Ultra took 206 ms for 35 seconds of audio on an M4 Max (`speech-models.md`). Even six people talking nonstop would use about 4% of that Mac [I].
- The cost is delay: text appears after the pause. For long turns, cut at about 15 seconds, or redo the open turn every second or two.
- If the owner wants text while people talk, keep two live copies and lend them to whoever is speaking. Queue a third voice.
- The pass after the Call runs on the same turns with Cohere Transcribe, again one at a time.
- No voice separation model is needed, unless several people share one account.
- **How others do it:** [ArcturusBot][arcturus] cuts after 700 ms without packets or at 15 seconds, and feeds one transcription thread [D]. [discord-scribe][scribe] records per person and transcribes afterwards [D]. [LiveKit's example][livekit] runs one cloud session per person [S], which suits cloud models, not local ones.

## 10. Tested, and live today
| Place | Voice receiving |
|---|---|
| Automated tests | Yes, against a fake Discord voice server with real encryption (`packages/bot-host/test/voice.test.ts:840-1379`) [S] |
| Real Discord | No recorded test. The box in Textile pull request 59 is unticked, and `DIRECTION.md:258` still lists it as next [D] |
| Staging | Deployed. Its bot hosts moved to the owner's home cluster on 24 December and are updated by hand (`DIRECTION.md:194-196`) [D]. I did not check that voice works there |
| Production, `textile.cx` | No. It has only the site, sign-in and waitlist until the next release, which waits on the Google account [D] |
| The older public relay | No voice. It is the earlier stateless relay (`DIRECTION.md:205`) [D] |

Discord does not document or support bots receiving voice, so it can break without notice (`voice-receive.md:9-24`) [D].

## Changes Textile needs, ranked
1. **A "recording" notice.** Without it, people are not told that Steno keeps their words. Blocks any Call with other people.
2. **Issue 128, plus a list of the bots Steno may use.** Steno should not hold a bot token. Blocks a public release, not the owner's own use.
3. **Sequence, timestamp, stream ID and arrival time per packet.** Makes loss visible and timing exact. Ask for it in the query, so other agents are unaffected.
4. **Say why.** A reason on `leave`, an event when receiving stops, and separate close codes for "kicked" and "lost Discord". Whether to reveal an opt-out is the owner's decision.
5. **Issue 104.** If someone deletes the notice, the bot keeps listening. That matters more for a recorder.
6. **Return the signed-in user's ID with the tokens.** Steno then knows which Speaker is the owner.
7. **Leave after some minutes without a socket.** Otherwise a crashed Steno leaves a bot sitting in the channel.

Smaller: issue 105 (a replayed click can undo an opt-out) and issue 97 (reconnect loops skip the bot's rate limiter, so Steno must wait between tries).

## Test on a real call
Test 1 decides whether any of this holds.
1. Two people and the bot, on staging: does each voice arrive under the right ID?
2. Join late, while people are already talking or muted. Who is listed, and how much is lost?
3. Someone joins and leaves mid-sentence. How long is the gap for the others?
4. One hour with six people: lost audio, drift between Speakers, and memory on the bot host.
5. Play a click into both the mic and Discord. How far apart are they, and does that change?
6. Do packet timestamps keep counting through silence? Change 3 relies on it.
7. Opt out, undo, then opt out of all bots, each while speaking.
8. Move the bot, kick it, and delete the notice. Then restart the bot host and redeploy central mid-Call.
9. Drop the Mac's Wi-Fi for 5 and 60 seconds, close the lid, and stay silent for 10 minutes.
10. Mute in Discord and use Talk. Check that nothing reaches the transcript.

[craig]: https://github.com/CraigChat/craig/blob/7d63b19ef6b468b0a4df9420925aeffd6281c1b1/apps/bot/src/modules/recorder/recording.ts
[arcturus]: https://github.com/UmutGulmez/ArcturusBot/blob/4c9d5c922fd660ef9c5fcaba9dbc3aa53cc1ed54/README.md
[scribe]: https://github.com/Fishb0ness/discord-scribe
[livekit]: https://github.com/livekit/agents/blob/main/examples/other/transcription/multi-user-transcriber.py
[cf]: https://developers.cloudflare.com/network/websockets/
