# Design

The window and the menu are StenoTab's, rebuilt with GPUI Kit. The bar for Talk is new.

## Layout

- A sidebar of 205 points, and one page of at most 900 points wide. The window is 1020 by 780, and never smaller than 820 by 620.
- A page is a list of sections, each with rows and a thin line between them. No cards.
- Home is one list per day, with dictated texts and Calls together.
- Models shows one table for one job. A model that can't do the job is left out. A model that doesn't fit this Mac stays, in grey and at the end.
- The model in use is on top when a list opens. Rows never move while the list is open.
- Whatever is deleted can be brought back with Undo, which floats over the page. Only Delete All asks first, because it can't be undone.

## Look

- Colours are in `theme.json`, for light and dark. `Look` names them by what they are for.
- They are Apple's colours. The grey, blue and green are darker in light mode, and the blue on dark is lighter, so text in them has a contrast of at least 4.5.
- The system font at 13 points, and 11 for a second line. StenoTab used 10, which is hard to read.
- Icons are Apple's own symbols, as in StenoTab. Controls that GPUI Kit draws itself keep its icons.
- Buttons and text fields are 24 points high. Corners are 6 points on controls, 8 on sidebar rows and 18 on the bar.

## Motion

- Nothing moves for decoration. The meter of the bar follows the voice. With reduced motion, its lines keep their height and change in strength.

## Text

- Titles of sections and menu lines use capitals like macOS does. Everything else is written as a sentence.
- A second line under a title only says what the title can't.
- A Mode says what it does now, such as "Recording" or "Needs Permission".

## The bar

- 440 by 60 points in every state, so it never jumps. It shows two lines at most, and the newest words when there are more.
- Clicks go through it to the app below, except when it offers Copy or asks something.
- A text that didn't land is a normal end, not an error: grey, with its own words and Copy. It says what the owner can do.
- What went wrong has a title, and a second line with what helps. The bar goes away by itself, so nothing in it is the only place where something can be found.
- It asks about a correction only when nobody is dictating.
