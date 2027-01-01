# Design

The window and the menu are StenoTab's, rebuilt with GPUI Kit. The pill for Talk is new.

## Layout

- A sidebar of 205 points, and one page of at most 900 points wide. The window is 1020 by 780, and never smaller than 820 by 620.
- A page is a list of sections, each with rows and a thin line between them. No cards.
- Home is one list per day, with dictated texts and Calls together.
- The search on Home shows what was found in the same list: each text, turn or line of the Notes with the words around the match, and the words in bold. A result in a Call opens it at that moment. The arrow keys go from the field through the results.
- Models shows one table for one job. A model that can't do the job is left out. The score is only there for jobs where models have one. A model that doesn't fit this Mac stays, in grey and at the end.
- The model in use is on top when a list opens. Rows never move while the list is open.
- A row has one button that says what a click does. Download gets a model and then uses it, and until it is there the job stays with the model that it has. Use switches at once. A model without a job has a small bin beside its button. It comes back with Download, so it needs no Undo.
- The line under a name says how much a model takes, and why it didn't come: the download stopped, or how much room it needs and how much is free.
- That line also says when the text of a Call comes after each pause, for a model that can't write word by word.
- Talk and Calls each have their own speech model. A Call that runs stays with the one that it began with.
- Whatever is deleted can be brought back with Undo, which floats over the page. Only Delete All and what Tab learned ask first, because those can't be undone.

- A row for a key shows the key in use. A click waits for another one, and its second line says how to keep the old one, or why the last one can't be it. Whoever goes elsewhere keeps the old key.

## Look

- Colours are in `theme.json`, for light and dark. `Look` names them by what they are for.
- They are Apple's colours. The grey, blue and green are darker in light mode, and the blue on dark is lighter, so text in them has a contrast of at least 4.5.
- The system font at 13 points, and 11 for a second line. StenoTab used 10, which is hard to read.
- Icons are Apple's own symbols, as in StenoTab. Controls that GPUI Kit draws itself keep its icons.
- Buttons and text fields are 24 points high. Corners are 6 points on controls, 8 on sidebar rows and 18 on the pill.

## The menu bar

- One icon stands for everything: three lines of text. Settings has a switch for an icon for each Mode that is on instead.
- Those are a voice for Talk, a phone for Call and the sign of the Tab key for Tab. They are Apple's symbols, as heavy as the three lines.
- The icon of a Mode is pale while that Mode can't work, as macOS does it. The time of a Call stands beside the one for Call. VoiceOver and the tooltip say the rest: "Tab: Paused During the Call".
- Its menu has only what belongs to that Mode, then Open Steno and Quit Steno.
- A Mode that is turned off has no icon. When all are off, the icon for everything is back, because somebody has to be able to reach Steno. A Call that still runs keeps its icon until it ends.

## Motion

- Nothing moves for decoration. The lines of the pill follow the voice, and it grows when it has something to show. With reduced motion, the lines keep their height and change in strength, and the pill changes its size at once.

## Text

- Titles of sections and menu lines use capitals like macOS does. Everything else is written as a sentence.
- A second line under a title only says what the title can't.
- What went wrong with a model is one sentence, where its text would be: the key isn't accepted, there is no credit, there is no connection, or the model doesn't exist.
- A Mode says what it does now, such as "Recording" or "Needs Permission".

## The pill

- While somebody talks, a small dark pill stands at the bottom of the screen with only lines, 71 by 36 points. It is dark in light mode too, because it floats over any app.
- The line in the middle shows how loud it is now, and the ones beside it show what was just before. In silence they are almost flat.
- With the first words, or with something to say, it grows from its middle to 440 by 60 points, in one movement of 0.18 seconds. It has no sizes in between, so it moves once.
- It shows two lines of text at most, and the newest words when there are more. One line stands in the middle, so it moves up a little when the second one comes.
- Words that can still change are grey. When a piece of speech is cleaned, its text takes their place in the full color. That is what will be inserted.
- After the release the whole text stands there for a moment as it was inserted, with a green check mark where the lines were.
- Hands-free has a cross that throws away, as Escape does, and a check mark that inserts. Clicks go through the pill everywhere but on a button, and it never takes the keyboard.
- A text that didn't land is a normal end, not an error: grey, with its own words and Copy. It says what the owner can do.
- What went wrong has a title, and a second line with what helps. The pill goes away by itself, so nothing in it is the only place where something can be found.
- It asks about a correction only when nobody is dictating.
- VoiceOver says "Listening" and "Inserted in Mail", and never the live words.

## Tab

- The suggestion is grey text behind the cursor, in the size and the font of the field. Nothing else shows, and nothing says that Tab is thinking.
- Tab takes one word and Option+Tab takes everything. Without a suggestion both keys belong to the app.
- The menu says why nothing comes: no permission, no model, little memory, a Call that needs it, or StenoTab that still runs.
- What Tab learned is private, so the window only shows how many texts that are, with a button to delete them. That asks first, because it can't be undone.
- The words that Tab learned show after a click on Show Words, 60 at a time. The ones that save the most letters come first, and the search finds the rest. Each can be deleted, with Undo.
- Setup asks for a look at the window as a permission of its own, and Tab works without it. macOS gives it only to a new start of Steno, so after the click the row says that, with a button that does it.
- macOS can write grey text of its own at the same place. Setup says whether that is on, and only the owner turns it off.
- When there is writing from StenoTab, Setup offers to bring it over: one row, one button, and in the same line how far it is or why nothing came. Without it there is no row.

## The window of a Call

- A window of its own, 1020 by 720 points and never smaller than 640 by 440, so a Call can stay beside other work. Each Call opens in its own.
- The header holds the title, one line under it and at most three buttons. That line has a fixed place, so nothing moves when something goes wrong. It shows how long the Call takes and only the most important thing beside that: a full disk, then missing sound, a mute, the reminder, and last that the mute of the app can't be read. Whether the owner's microphone is in the Call stands beside the time in all of these, as a sign.
- End Call is the only blue button while a Call runs. Before the first word it is Copy Sentence, in the empty transcript.
- The transcript shows a name only when somebody else begins, with the moment beside it. Lines are at most 720 points wide. Uncertain words are grey and come after the certain ones.
- A selection highlights exactly what Copy gives, names included. A turn that is cleaned while the selection ends in it keeps its raw text until the selection is gone.
- A line of the Notes is plain text until it is clicked, and then a field. The blue time beside it goes to where it was said, and selects that.
- The panes are the transcript and the Notes, and every draft and whiteboard gets one beside the Notes. They can be dragged by their title. The View menu does the same for the keyboard. None of them closes, because nothing would bring it back.
- A draft shows as finished text. Edit shows its Markdown, Escape is Done, and PDF saves it for paper once it is written.
- Open in T3 Code starts a thread there with the draft filled in, and the owner sends it. So Steno never says that it was sent. The button has its own line under the draft, and a sentence beside it says when the text went on the clipboard because it is too long for that.
- Delete takes a draft away with its pane. Undo floats over the window for half a minute.
- New asks in one line what it should be, for a draft and for a whiteboard. Under it is the folder that drafts of this Call may read, with who gets the files.
- A whiteboard feels like Excalidraw: the same letters and numbers for the tools, scroll to move, pinch or ⌘ and scroll to zoom, Space to pull it. It opens at a size that can be read, from the top left corner, and Show All shrinks it until everything is in sight.
- The tools are in one bar at the bottom. Right above it is a second one with all that can be chosen for what is selected, or for what the tool draws next: color, fill, line, order, and align from two things on. Nothing opens a menu, and nothing stands at the selection, because there is always something beside it.
- What was chosen last is also what the next thing gets. After a shape the hand selects again, and only the pen, the eraser and the hand stay.
- A selected thing has a thin line in the accent color a little outside of it, that follows its corners. A line or an arrow only shows its grips. More things have one frame around all, and a faint line each.
- In the dark, all colors of a board turn around as in Excalidraw, so its files look the same in both. Images keep their colors.
- With the keyboard, Tab goes through everything as somebody reads. The arrow keys move a thing a little and with Shift further, Return writes in it, and Return with a tool puts something new in the middle. VoiceOver says what a thing is, what it says, and what its arrows go to.
- Copy, Cut and Paste work with other boards and with Excalidraw. What is pasted comes to the pointer, or to the middle when that is somewhere else. A text becomes a text on the board, and goes into the one that somebody is writing.
- All letters that are written in one go are one thing to undo, and so is all that an agent did in one go.
- The sentence about the recording is in the first language of the Mac that Steno knows, English or Dutch. The owner can change it in Settings, and an empty field brings Steno's own back.
