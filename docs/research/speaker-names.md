# Naming Speakers in Teams, Zoom and MiCollab on a Mac

Checked 2026-12-25 by reading source, pull requests, live-test reports and vendor guides. Nothing was run on a Mac.

## Answer

- **Teams desktop: yes.** Each person's tile gains a fixed marker while they talk. Several projects read it, and two published live measurements.
- **Zoom desktop: yes, but it moved.** Zoom 7.1.9 wrote "active speaker" on the tile. On 7.2.5 testers no longer see it. The speaker's tile moves to the end of the list instead.
- **MiCollab: unproven.** Its call window shows the caller's name. I found no project that reads it. For one-to-one calls that name is enough.
- **Web versions: weak.** I found no reader for Teams or Zoom in a browser that was tested on a Mac. A browser extension is the likely route.
- Let the app's marker vote on each separated voice. Leave the voice as "Speaker 1" when the vote is unclear.
- **Biggest risk:** on macOS 27.3, allowing Steno for Teams alone does not work. The tiles live in a hidden helper app.
- **Build order:** names by hand and from the calendar, one-to-one calls, Teams, Zoom, then browsers.

Labels: **[source]** read in source, **[documented]** vendor documentation, **[reported]** a pull request, issue or vendor blog, **[inferred]** my conclusion.
"The tree" means the list of window elements macOS gives to apps with permission.

## Microsoft Teams

| | Desktop (`com.microsoft.teams2`) | Web |
| --- | --- | --- |
| Names | Tile, role `AXMenuItem` or `AXImage`. The full name is in its `AXStaticText`. [source: [Pennel][p-obs]] | Same page code, so probably similar [inferred] |
| Speaking now | Class `vdi-frame-occlusion` on a direct child of the tile [source: [Pennel L109][p-obs]] | Same class used by browser bots [reported: [hex 3346][hex-teams]] |
| Muted | `muted` in the label. A muted tile has no marker element. [reported: [hex 3346][hex-teams]] | Not checked |
| Own tile | Label starts with `Myself video`. Class `vdi-dynamic-occlusion`. [reported: [hex 3346][hex-teams]] | Not checked |
| Compact view | Group labelled `<Name> is speaking` [reported: [hex 3346][hex-teams], also in [EnviousWispr L752][ew]] | None |
| Minimised | Nothing readable [reported: [Pennel evidence][p-ev]] | A browser shows only each window's front tab [source: [Anarlog adapter][a-ad]] |
| Status | **Works today** | **Untested** |

## Zoom

| | Desktop (`us.zoom.xos`, window `zm.meeting.window.main`) | Web |
| --- | --- | --- |
| Names | Tile, role `AXTabGroup`: `Ana Ruiz, Computer audio unmuted, Video off` [source: [Nook][n-zoom]] | Class `video-avatar__avatar-footer` [reported: [Vexa 538][vexa]] |
| Speaking, 7.1.9 | `active speaker` at the end of that label, with three or more people [source: [Nook L45][n-zoom]] | Class ending `__video-frame--active` [reported: [Vexa 538][vexa]] |
| Speaking, 7.2.5 | No label. The tile moves to the end of the list. In Speaker view the one tile changes name. [reported: [hex 3611][hex-zoom]] | Same as above |
| Muted | In the tile label [source: [Nook][n-zoom]] | Not checked |
| Own tile | `(me)`, only while the participants panel is open [source: [Nook][n-zoom]] | Not checked |
| Other Space | Still readable [reported: [hex 3611][hex-zoom]] | Front tab only [source: [Anarlog adapter][a-ad]] |
| Minimised | Reports conflict, see below | None |
| Status | **Works today, fragile** | **Untested.** Granola says its web client is unsupported. [documented: [Granola][g-zoom]] |

## MiCollab

| | Desktop (`com.mitel.micollab.mac`, 10.3.10) | Web |
| --- | --- | --- |
| Caller name | In-call window shows name, number and picture [documented: [Mac guide 10.3][m-mac]] | Same feature family [inferred] |
| Readable by Steno | **Unknown.** No reader found. | **Unknown** |
| Speaking now | Nothing documented | Nothing documented |
| Built with | Probably not Electron. The download is 18.9 MB. [documented: [App Store record][m-store], conclusion inferred] | Browser |
| Status | **Must be tested** | **Must be tested** |

## The two sides on "speaking" signals

Anarlog's helper says: "No app has shown a speaking signal, so observations never carry one." [source: [README L27][a-readme]] The Zoom and Teams projects say otherwise. **The evidence supports the other projects.** Anarlog is right only about what it looked at.

| App | Verdict | Why |
| --- | --- | --- |
| Zoom | A signal exists | Anarlog's sample is Zoom 7.1.9 with two people. [source: [AdapterTests][a-t1]] Nook found that Zoom marks nobody in a two-person call. [source: [Nook][n-zoom]] Nook saw the marker on the same version with three people. [reported: [Nook PR 51][n-pr]] |
| Teams | A signal exists | Anarlog's sample call has one person in it. [source: [TeamsAdapterTests][a-t2]] Its reader never asks for DOM classes, which is where the marker is, and never switches on the web tree. [source: [AXSnapshotReader][a-snap]] |
| Meet | A signal exists, outside this route | Anarlog reads the lit outline with its own browser extension. [source: [meeting-speakers.js][a-ext]] |
| Webex | No evidence either way | I found no project that reads one. |

Anarlog's code always returns `speakerStatus: "unavailable"`. That is a fixed value, not a test result. [source: [MeetingAdapter][a-ad]] Its warning still helps: unmuted is not the same as speaking.

## Details: Teams

**How well it works**
- 23-minute work call, 13 remote people, 4 checks a second: the marked person was right in 81% of 154 speech pieces. The tester calls that an upper bound, because the marker helped make the answer key. [reported: [hex 3346][hex-teams]]
- Misses were mostly one-word replies and crosstalk. Once, the wrong tile stayed lit for a 25-second monologue. [reported: same]
- Two or more tiles were lit in 20% to 26% of marked reads there, and 25% to 40% in Pennel's six-person call. [reported: [hex 3346][hex-teams], [Pennel 182][p-182]]
- Pennel's controlled call with two guests had no wrong automatic names in its solo sections. It used the free version of Teams, in English. [reported: [evidence][p-ev]]
- Pennel has not proven it on a work or school call. [reported: [PR 275][p-275]]
- One project says the class switches "out of step with speech" and reads the ring's opacity instead. I saw no sign of that value in the tree. [reported: [vibeconf 851][vibe]; last part inferred]

**Cost.** Pennel checks twice a second. It rereads only the tile holders, about 29 ms, and rescans everything every 10 seconds. [source: [observer L466][p-obs], [sampler L19][p-ev-rs]; timing reported: [PR 189][p-189]] A join makes saved tiles stale. [reported: [hex 3346][hex-teams]]

**Traps**
- Teams shows almost nothing until asked. Set `AXManualAccessibility`. Some projects needed `AXEnhancedUserInterface`. [source: [Pennel L835][p-obs]; reported: [hex 3346][hex-teams]]
- Match the class exactly. Every tile has `vdi-occlusion`. [reported: [hex 3346][hex-teams]]
- Only tiles on the visible page exist. While you share, the main window keeps frozen tiles, so read the compact view. [reported: same]
- Pennel pauses when the window is hidden, covered or in another Space. Nobody has reported whether the tree stays readable there. [reported: [PR 275][p-275]]
- Take the name from the text element. Names can contain commas. [source: [Pennel L104][p-obs]]
- The speaking class does not depend on language. Tile and own-tile wording does. Pennel lists Dutch wording, but has not tested it live. [source: [Pennel L111 and L310][p-obs]; reported: [PR 189][p-189]]

**Permission on macOS 27.3**
- Allowing "Microsoft Teams" does not cover "Microsoft Teams WebView Helper", which holds the call page. [reported: [Recall.ai][recall]]
- A second developer measured the same failure on 24 November. They tell people to use full access. [reported: [gaspery 47][gasp]]
- The narrow route means typing a long path by hand. The path contains a version number, so an update may break it. [path reported: [Recall.ai][recall]; breakage inferred]

## Details: Zoom

**The label came and went**
- 7.1.9 has it. [reported: [Nook PR 51][n-pr]] Two testers on 7.2.5 did not see it, and EnviousWispr notes the same. [reported: [hex 3611][hex-zoom]; source: [EnviousWispr L588][ew]] Earshot also lost it and switched to tile order. [reported: [Earshot 277][e-277]]
- So read both: the label if present, else tile order. Earshot does this. [source: [speaker-names.md][e-doc]]

**How well tile order works, on 7.2.5** [all reported: [hex 3611][hex-zoom]]
- It named 451 of 495 remote lines in a nine-person call, and 1,666 of 1,806 in a 13-person call.
- In calls with up to 29 people, the moved tile was the caption speaker in 20 of 22 moves.
- It works in Gallery and Multi-speaker view, and needs no captions.
- Short replies such as "yeah" do not move a tile.
- During a share, a new name added at the end is also the speaker.
- A breakout room replaces the window. Find it again.

**Your own tile moves too.** Nothing marks it while the panel is closed. One tester matched the Mac account's full name, which worked on four calls. Matching against the mic once picked a remote person, because their voice came through the speakers. [reported: [hex 3611][hex-zoom]] Try the name first, then let the mic vote over several moves. [inferred]

**Two people.** Zoom marks nobody. The only other tile must be the Speaker. [source: [Nook][n-zoom]] Tile order needs three tiles. [source: [Earshot][e-doc]]

**Minimised.** One tester on 7.2.5 found only three title-bar buttons. [reported: [hex 3611][hex-zoom]] EnviousWispr handles a small window with one tile, or the text `Talking: <name>`, seen on 7.1.9 and 7.2.5. [source: [EnviousWispr L578][ew]] It may depend on a Zoom setting. [inferred]

**Languages.** Zoom's labels are translated. EnviousWispr reads the words from Zoom's own language files. It takes "active speaker" from a separate list, which has Dutch `Actieve spreker`. [source: [ZoomLabels][ew-labels]] Tile order needs only the status words to find names. [inferred]

**Limited permission.** I found no hidden-helper problem reported for Zoom.

## Details: MiCollab

- **Call window.** The 10.3 Mac guide says the name, number and picture appear in the in-call window. A background call shows a notification with less certain content. [documented: [Mac guide][m-mac]]
- **Private callers.** Unpublished numbers still show the contact's name. Restricted callers show "Unknown caller". [documented: same]
- **Floating call window.** Minimising during a call opens a small call window, unless that setting is off. It may keep the name readable. [documented: same; second part inferred]
- **Group video.** Meetings open in a separate Meetings app or the browser. Steno must record that app, not MiCollab. [documented: same; conclusion inferred]
- **Call history.** The client shows the last 150 calls and syncs them with the server. [documented: [admin guide 10.1][m-admin]] The guide names local log files only for Windows. A readable Mac copy is unknown.
- **Tel links.** They start calls. They do not report incoming ones. [documented: same]
- **Recorder button.** The 7.2 guide says the softphone saved recordings on the user's computer. [documented: [admin guide 7.2][m-72]] The 10.3 Mac guide only describes recording voice messages. Treat it as gone until seen.
- **Phone system events.** Mitel's Integration Gateway sends call events and can add the outside caller's name. [documented: [OIG guide][m-oig]] It is a server the phone administrator runs, so it is no first step. [inferred]
- **Mitel's cloud service.** It can push ringing events to a client app, for "supported Mitel phones". The call record lists the caller's extension or number, not a name. [documented: [API guide][m-api]] Whether MiCollab calls appear there is unknown.

**Plan for one-to-one calls [inferred]:** read the in-call window once, and again when it changes. If one name shows and voice separation finds one remote voice, use that name. If a second voice appears, for example after a transfer or conference, stop and ask.

## Matching a marker to a voice

What others do:

| Project | Checks | Shift for delay | A voice gets a name when |
| --- | --- | --- | --- |
| [Nook][n-match] (Zoom) | 1 per second | 0.75 s | At least 3 s, 60% of marked time, twice the runner-up |
| [Earshot][e-time] (Zoom) | 1 per second | 1.2 s | One name covers over half the line, all others under a fifth |
| [meeting-notes][mn] (Zoom) | 5 per second | Window widened 0.5 s before, 0.25 s after | At least 0.25 s and a clear lead |
| [Pennel][p-fuse] (Teams) | 2 per second | 0.4 s | 75% agreement, 3 s, 30% of the voice's speech |
| [Anarlog][a-fuse] (Meet) | 5 per second | 0.5 s | 60% share, 2 s, 25% of the voice's speech |

[source for all rows] Pennel applies a name without asking only at 90% agreement, 10 seconds, three clean turns and 50% coverage. [documented: [desktop.md][p-doc]]

**Rules for Steno** [inferred from the above]
1. Check 4 times a second. Store the time, the names shown and who is marked.
2. Use the same clock as the audio. Keep the shift per app and per signal: about 0.4 s for Teams, 0.2 s for Zoom tile order, 1.2 s for Zoom's label. Measure each one on the Mac.
3. Vote per voice over the whole Call, not per line. In one Zoom call every one of six voices mapped to one name. [reported: [hex 3611][hex-zoom]]
4. Start with Pennel's limits: 75%, 3 seconds, 30%.
5. **Overlap:** two people marked count half each. Three or more count for nothing. Pennel does this. [reported: [PR 275][p-275]]
6. **Gaps:** a hidden window is missing evidence, never "nobody spoke". [reported: same]
7. **Shared room:** one name on several clearly different voices is a room. Show "Boardroom, voice 1" as Nook does. [source: [matcher][n-match]] Pennel suggests no person there. [documented: [desktop.md][p-doc]]
8. **Same name twice:** give neither. [reported: [PR 275][p-275]]
9. Never give the owner's own name to a voice in the app's Source.
10. A name the owner typed always wins. Mark automatic names as automatic.

The marker and voice separation fix each other's mistakes. On the Teams call above, separation split one person into three voices, but got the 25-second monologue right. [reported: [hex 3346][hex-teams]]

## Other local sources of names

| Source | Use | Limit |
| --- | --- | --- |
| Calendar invites | Suggestions when the owner names a voice. Pennel and Nook both do this. [documented: [desktop.md][p-doc]; reported: [Nook PR 51][n-pr]] | Invited is not present. Skip rooms. |
| Participant list | Zoom `Participants list`, Teams `Attendees`. [source: [Anarlog][a-ad]] | Only while the panel is open. English labels. |
| Window title | Teams uses the meeting's title. [reported: [hex 3346][hex-teams]] | Good for matching the calendar event, not for names |
| Zoom captions | Names each line in `Closed caption subtitles`. [reported: [hex 3611][hex-zoom]] | About 1.8 s late. Must be on. Unreadable for one tester. |
| Teams captions | Appear 1 to 3 s after the speaking ring. [reported: [vibeconf 851][vibe]] | I found no tested Mac reader |
| Zoom local recording | One audio file per person, with the name in the file name. [documented: [Zoom][z-rec]] | Host must allow it, everyone sees it, and it comes after the Call |
| Browser extension | Reads the page itself. Anarlog's covers Meet only. [source: [manifest][a-man]] | One more thing to install and keep working |
| Reading the picture | MeetMouse reads names from window images, but marks Teams unsupported. [source: [capture][mm]] | Needs screen recording permission |
| Remembered voices | Names regulars in any app, MiCollab included. meeting-notes does it locally. [source: [speakers.js][mn-voice]] | Stores a voiceprint. Needs the owner's explicit yes. |

## Build order

1. **Names by hand, with calendar suggestions.** Works for every app. Everything else falls back to it.
2. **One-to-one calls.** One remote voice and one name. Do the MiCollab window test first.
3. **Teams desktop.** Its marker is a direct signal, and several projects read it the same way.
4. **Zoom desktop.** Label first, tile order second.
5. **Remembered voices**, if the owner wants them. This may be the only answer for MiCollab conference calls.
6. **Teams and Zoom in a browser**, through an extension, only if the owner uses them there.

Build one shared matcher and one small reader per app. Keep each app's labels and classes in a data file, so a changed label is a small fix.

**Licences:** Pennel and Nook are Apache 2.0. hex, quill, transcripted, meeting-notes and Anarlog are MIT. Earshot and EnviousWispr are GPL 3.0, so learn from them but don't copy. MeetMouse shows no licence.

## Test script for the Mac

Use macOS 27.3, a signed build and two helpers who agreed to it. MeetMouse's [ax-probe][mm-probe] or `hex dev call-window` can log the tree before Steno exists. Logs hold real names, so keep them local.

1. **MiCollab, 10 minutes, do this first.** Open Accessibility Inspector during a one-to-one call. Is the caller's name there? Note role and identifier. Repeat with the window hidden, minimised, and with the floater window on. Check for `Contents/Frameworks/Electron Framework.framework`. Look for a Recorder button.
2. **MiCollab, transfer and conference.** Does the name change? Does a second name appear?
3. **Teams permission.** Choose only "Microsoft Teams". Are the tiles readable? Add the WebView Helper by path. Then try full access. Update Teams and check again.
4. **Teams, three people, work account.** One talks for 20 seconds, then the next, then both. Log at 4 checks a second. Is the right tile marked, and how late?
5. **Teams states.** Dutch interface, compact view, sharing, minimised, covered, another Space, cameras on, more than one page of people.
6. **Zoom, two people, then three.** Note the version. Is `active speaker` there? Does the tile move? Does the owner's own tile move?
7. **Zoom states.** Dutch interface, Speaker view, sharing, minimised, another Space, breakout room.
8. **Shared room.** Two people on one laptop. Steno must not name both voices as the same person.
9. **Browser.** Repeat steps 4 and 6 in the owner's browser, then with another tab in front.
10. **Score it.** Count seconds named right, named wrong and left unnamed. Wrong names matter most.

## Not confirmed

- Whether 7.2 removed Zoom's label for everyone, or only in some views or setups.
- Dutch Teams. No project reports a live test.
- Teams on 27.3 with limited access rests on two developers. I found no Microsoft or Apple statement.
- Every accuracy figure comes from the project itself, on a handful of calls.

[p-obs]: https://github.com/pennel-app/pennel/blob/3149e32683870025e51a96574c5d050fa987d858/apps/macos-platform/Sources/PennelMacPlatform/MeetingSpeakerObserver.swift#L104
[p-ev-rs]: https://github.com/pennel-app/pennel/blob/3149e32683870025e51a96574c5d050fa987d858/apps/desktop/src-tauri/src/meeting_speaker_evidence.rs#L19
[p-fuse]: https://github.com/pennel-app/pennel/blob/3149e32683870025e51a96574c5d050fa987d858/core/src/meeting_app_evidence.rs#L157
[p-ev]: https://github.com/pennel-app/pennel/blob/3149e32683870025e51a96574c5d050fa987d858/docs/evidence/speaker-quality-22-101.md
[p-doc]: https://github.com/pennel-app/pennel/blob/3149e32683870025e51a96574c5d050fa987d858/docs/desktop.md
[p-182]: https://github.com/pennel-app/pennel/issues/182
[p-189]: https://github.com/pennel-app/pennel/pull/189
[p-275]: https://github.com/pennel-app/pennel/pull/275
[hex-teams]: https://github.com/anomalyco/hex/issues/3346
[hex-zoom]: https://github.com/anomalyco/hex/issues/3611
[ew]: https://github.com/saurabhav88/EnviousWispr/blob/1d12c1bbb1f21915a7941c24ad679c26b7b11e37/Sources/EnviousWisprServices/NativeCallSpeakerReaders.swift#L578
[ew-labels]: https://github.com/saurabhav88/EnviousWispr/blob/1d12c1bbb1f21915a7941c24ad679c26b7b11e37/Sources/EnviousWisprServices/ZoomLabels.swift#L132
[a-ad]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/tools/meeting-capture/Sources/MeetingAccessibility/MeetingAdapter.swift
[a-snap]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/tools/meeting-capture/Sources/MeetingAccessibility/AXSnapshotReader.swift
[a-readme]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/tools/meeting-capture/README.md?plain=1#L27
[a-t1]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/tools/meeting-capture/Tests/MeetingAccessibilityTests/AdapterTests.swift#L6
[a-t2]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/tools/meeting-capture/Tests/MeetingAccessibilityTests/TeamsAdapterTests.swift#L6
[a-ext]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/browser-meeting-extension/extension/meeting-speakers.js
[a-man]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/browser-meeting-extension/extension/manifest.json
[a-fuse]: https://github.com/fastrepl/anarlog/blob/cf696955d1667cd998fed76134d4cf90416dbf88/crates/transcript/src/meeting_speakers.rs#L14
[n-zoom]: https://github.com/wrnsnng/nook/blob/a6ff95349110acc1da0179d6730cb5a6af83d405/Nook/Services/Speakers/ZoomRosterReader.swift#L37
[n-match]: https://github.com/wrnsnng/nook/blob/a6ff95349110acc1da0179d6730cb5a6af83d405/Nook/Services/Speakers/SpeakerNameMatching.swift#L45
[n-pr]: https://github.com/wrnsnng/nook/pull/51
[e-277]: https://github.com/tapresle/Earshot-Notes/issues/277
[e-doc]: https://github.com/tapresle/Earshot-Notes/blob/0f0d69ba6c01f6937e3a6671e1fa838560081301/docs/decisions/features/speaker-names.md
[e-time]: https://github.com/tapresle/Earshot-Notes/blob/0f0d69ba6c01f6937e3a6671e1fa838560081301/src-tauri/src/speakers/timeline.rs#L5
[mn]: https://github.com/lucassynnott/meeting-notes/blob/03c44ed6a64ada1e68a85749a409510250170df2/src/zoom-accessibility.js#L22
[mn-voice]: https://github.com/lucassynnott/meeting-notes/blob/03c44ed6a64ada1e68a85749a409510250170df2/src/speakers.js
[mm]: https://github.com/noahdevkagan/meetmouse/blob/bd63f63245d6c19ead11c8bfa5798464d9927493/MeetingCoach/MeetingCoach/Engine/VisualSpeakerCapture.swift#L29
[mm-probe]: https://github.com/noahdevkagan/meetmouse/blob/bd63f63245d6c19ead11c8bfa5798464d9927493/scripts/ax-probe.md
[vibe]: https://github.com/wanderingstan/vibeconf-app/pull/851
[vexa]: https://github.com/Vexa-ai/vexa/issues/538
[recall]: https://www.recall.ai/blog/ax-app-access
[gasp]: https://github.com/holleyy/gaspery/pull/47
[g-zoom]: https://docs.granola.ai/help-center/taking-notes/speaker-attribution-zoom.md
[z-rec]: https://support.zoom.com/hc/en/article?id=zm_kb&sysparm_article=KB0076922
[m-store]: https://itunes.apple.com/lookup?id=1103663781
[m-mac]: https://www.mitel.com/sites/default/files/s3_imports/Applications/Collaboration/MiCollab/MiCollab%20Client/10.3/en/MiCollab%20for%20Mac%20Client%20End-User%20Online%20Help.pdf
[m-admin]: https://www.mitel.com/sites/default/files/s3_imports/Applications/Collaboration/MiCollab/MiCollab%20Client/10.1/en/MiCollab%20Client%20Administrator%20Guide.pdf
[m-72]: https://www.sunco.ca/wp-content/uploads/2016/12/Mitel-MiCollab-Client-Admin-Guide-7.2.pdf
[m-oig]: https://www.mitel.com/sites/default/files/s3_imports/Applications/Collaboration/Open%20Integration%20Gateway/4.3/EN/OIG%204.3%20Developer_Guide_callcontrol.pdf
[m-api]: https://developer.mitel.io/guides-resources/api-guides
