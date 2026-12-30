//! Tab's suggestion: where it is, how it looks, and when its keys count.
use super::*;
use objc2::AnyThread;
use std::collections::HashSet;
use steno_mac::{Around, Suggestion, Take};
use steno_tab::{Context, MAX_TOKENS, PAUSE, PromptSettings, Style, clean, prompt};
use steno_text::{Event, Llama, Model, Prompt, Reply, Request, Tools};

/// Pixels in a point. Two, like most Mac screens.
const SHARP: usize = 2;

/// A picture of a view that isn't on the screen, as rows of red, green, blue and opacity.
struct Picture {
    bitmap: Retained<NSBitmapImageRep>,
    width: usize,
}

impl Picture {
    fn of(view: &NSView) -> Self {
        let picture = Self::empty(view.bounds().size);
        view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &picture.bitmap);
        picture
    }

    fn empty(size: NSSize) -> Self {
        let (width, height) = ((size.width * SHARP as f64) as usize, (size.height * SHARP as f64) as usize);
        // SAFETY: without a place of our own for the pixels, AppKit makes one. The numbers describe eight bits for each
        // of four parts.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                width as isize,
                height as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                4 * width as isize,
                32,
            )
        }
        .expect("a bitmap");
        bitmap.setSize(size);
        Self { bitmap, width }
    }

    /// Puts it on top of what is drawn now, with its bottom left corner there.
    fn draw_at(&self, corner: NSPoint) {
        let (place, all) = (NSRect::new(corner, self.bitmap.size()), NSRect::ZERO);
        // SAFETY: no hints are given.
        unsafe {
            let over = NSCompositingOperation::SourceOver;
            self.bitmap.drawInRect_fromRect_operation_fraction_respectFlipped_hints(place, all, over, 1., false, None);
        }
    }

    fn pixels(&self) -> &[[u8; 4]] {
        let count = self.width * self.bitmap.pixelsHigh() as usize;
        // SAFETY: `of` asked for rows of exactly this many pixels of four bytes, and the bitmap owns them.
        unsafe { std::slice::from_raw_parts(self.bitmap.bitmapData().cast(), count) }
    }
}

/// Pixels with a letter on them, by column and row.
type Ink = HashSet<(isize, isize)>;

/// What is in one picture and not in the other.
fn added(full: &Picture, start: &Picture) -> Ink {
    let differs = |(a, b): (&[u8; 4], &[u8; 4])| (0..3).any(|part| a[part].abs_diff(b[part]) > 90);
    let pixels = full.pixels().iter().zip(start.pixels()).enumerate();
    pixels.filter(|(_, pair)| differs(*pair)).map(|(at, _)| spot(at, full.width)).collect()
}

fn spot(at: usize, width: usize) -> (isize, isize) {
    ((at % width) as isize, (at / width) as isize)
}

/// Left, top, right and bottom, in points.
fn edges(ink: &Ink) -> [f64; 4] {
    let (columns, rows) = (|| ink.iter().map(|spot| spot.0), || ink.iter().map(|spot| spot.1));
    let sides = [columns().min(), rows().min(), columns().max(), rows().max()];
    sides.map(|side| side.unwrap_or(-1) as f64 / SHARP as f64)
}

/// How much of one has the other within one pixel.
fn covered(one: &Ink, other: &Ink) -> f64 {
    let is_near = |(x, y): &&(isize, isize)| (-1..=1).any(|a| (-1..=1).any(|b| other.contains(&(x + a, y + b))));
    one.iter().filter(is_near).count() as f64 / one.len().max(1) as f64
}

/// Keys that nobody else's keyboard notices.
#[derive(Default)]
struct MadeUp {
    on: RefCell<Vec<Shortcut>>,
    typed: RefCell<Vec<Shortcut>>,
}

struct Handle(Rc<MadeUp>);

impl Keys for Handle {
    fn turn_on(&self, shortcut: Shortcut) {
        self.0.on.borrow_mut().push(shortcut);
    }
    fn turn_off(&self, shortcut: Shortcut) {
        self.0.on.borrow_mut().retain(|on| *on != shortcut);
    }
    fn type_it(&self, shortcut: Shortcut) {
        self.0.typed.borrow_mut().push(shortcut);
    }
}

fn suggestion() -> (Suggestion, Rc<MadeUp>, [Shortcut; 2]) {
    let keys = Rc::<MadeUp>::default();
    let [all, word] = ["Tab", "alt+Tab"].map(|text| text.parse().expect("a shortcut"));
    (Suggestion::with_keys(Box::new(Handle(keys.clone())), all, word, main_thread()), keys, [all, word])
}

fn around() -> Around {
    fixed().around().expect("a readable field")
}

/// Where the letters of the suggestion are in the window.
fn ghost_ink(suggestion: &Suggestion, window: &NSWindow) -> Ink {
    let panel = suggestion.panel();
    let picture = Picture::of(&panel.contentView().expect("its view"));
    let (inside, outside) = (panel.frame(), window.frame());
    let points = SHARP as f64;
    let left = ((inside.origin.x - outside.origin.x) * points).round() as isize;
    let below = inside.origin.y + inside.size.height - outside.origin.y;
    let top = ((outside.size.height - below) * points).round() as isize;
    let pixels = picture.pixels().iter().enumerate();
    let letters = pixels.filter(|(_, pixel)| pixel[3] > 100).map(|(at, _)| spot(at, picture.width));
    letters.map(|(x, y)| (x + left, y + top)).collect()
}

struct Case {
    name: &'static str,
    font: (&'static str, f64),
    manner: Manner,
    before: &'static str,
    text: &'static str,
}

const CASES: [Case; 9] = [
    Case {
        name: "a small font",
        font: ("Helvetica", 13.),
        manner: Manner::Takes,
        before: "Dit is",
        text: " een voorstel",
    },
    Case { name: "a big font", font: ("Georgia", 28.), manner: Manner::Takes, before: "Dit is", text: " een voorstel" },
    Case { name: "a fixed width", font: ("Menlo", 14.), manner: Manner::Takes, before: "let x =", text: " maak(een);" },
    Case {
        name: "the third line",
        font: ("Helvetica", 16.),
        manner: Manner::Takes,
        before: "een\ntwee\ndrie",
        text: " en vier",
    },
    Case {
        name: "a new line",
        font: ("Helvetica", 16.),
        manner: Manner::Takes,
        before: "een\ntwee\n",
        text: "daarna drie",
    },
    Case {
        name: "a cursor without a height",
        font: ("Helvetica", 16.),
        manner: Manner::HidesCursor,
        before: "een\nDit is",
        text: " een voorstel",
    },
    Case {
        name: "right to left",
        font: ("Arial Hebrew", 18.),
        manner: Manner::Takes,
        before: "שלום לכם",
        text: " חברים טובים",
    },
    Case {
        name: "a hidden font",
        font: ("Georgia", 18.),
        manner: Manner::HidesFont,
        before: "Hier staat al wat tekst",
        text: " en nog een stuk",
    },
    Case {
        name: "a hidden font with a fixed width",
        font: ("Menlo", 14.),
        manner: Manner::HidesFont,
        before: "Hier staat al wat tekst",
        text: " en nog een stuk",
    },
];

/// Compares the suggestion with the same letters written by the field itself.
fn places(uses_new_engine: bool) {
    let field = Field::new(uses_new_engine, main_thread());
    let window = window(&field);
    let page = window.contentView().expect("a page");
    let (suggestion, ..) = suggestion();
    let engine = if uses_new_engine { "new" } else { "old" };
    for Case { name, font: (font, size), manner, before, text } in CASES {
        field.setFont(NSFont::fontWithName_size(&NSString::from_str(font), size).as_deref());
        let end = |text: &str| text.encode_utf16().count();
        field.start(manner, &format!("{before}{text}"), 0, 0);
        let full = Picture::of(&page);
        field.start(manner, before, end(before), 0);
        let real = added(&full, &Picture::of(&page));
        let around = around();
        let is_shown = suggestion.show(text, &around);
        if name == "right to left" && !uses_new_engine {
            // This engine keeps such a line at the left edge, and every new letter pushes the others away. So there is
            // no room where the next one comes.
            check("right to left at the left edge has none", !is_shown, is_shown);
            continue;
        }
        let ghost = ghost_ink(&suggestion, &window);
        let same = covered(&ghost, &real).min(covered(&real, &ghost));
        let (a, b) = (edges(&ghost), edges(&real));
        let off: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
        // Without the font, the letters look a little different. They are as tall and as wide, and start in one place.
        let is_right = if manner == Manner::HidesFont {
            let writing = around.writing.as_ref().expect("a cursor");
            let far = (b[2] - b[0]) * 0.08;
            writing.font.is_none() && off[0].abs() <= 3. && off[2].abs() <= far && off[3].abs() <= 2.
        } else {
            same > 0.97 && off.iter().all(|off| off.abs() <= 0.5)
        };
        check(
            &format!("{name}, {engine} engine"),
            is_shown && is_right,
            (off, format!("{:.0}% the same", same * 100.)),
        );
    }
}

pub fn tab() {
    start_app();
    set_scene(|_| false);
    places(false);
    places(true);
    edge();
    scrolled();
    lives_and_goes();
}

/// Long suggestions stop inside the field, and one that has no room isn't there.
fn edge() {
    let field = Field::new(true, main_thread());
    let window = window(&field);
    field.setFont(Some(&NSFont::systemFontOfSize(16.)));
    let (suggestion, keys, _) = suggestion();
    let text = " en dit gaat nog een heel eind door tot ver voorbij de rand van dit veld en verder";
    field.start(Manner::Takes, "Een regel", 9, 0);
    let is_shown = suggestion.show(text, &around());
    let right = suggestion.panel().frame().origin.x + suggestion.panel().frame().size.width;
    let edge = window.frame().origin.x + SIZE.width;
    check("a long one stops inside the field", is_shown && right <= edge && right > edge - 90., edge - right);

    let before = "m".repeat(43);
    field.start(Manner::Takes, &before, 43, 0);
    let room = around().writing.map(|writing| writing.room);
    let is_shown = suggestion.show(" voorstel", &around());
    let is_right = !is_shown && keys.on.borrow().is_empty() && room.is_some_and(|room| room < 60.);
    check("without room for a word there is none, and no key either", is_right, (is_shown, room));
}

/// A cursor that was scrolled away has no suggestion.
fn scrolled() {
    let mtm = main_thread();
    let field = Field::new(true, mtm);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::new(NSPoint::new(0., 0.), SIZE));
    scroll.setDocumentView(Some(&field));
    let _window = window(&scroll);
    field.setFont(Some(&NSFont::systemFontOfSize(16.)));
    let (suggestion, ..) = suggestion();
    let text = "regel\n".repeat(60);
    field.start(Manner::Takes, &text, 5, 0);
    field.scrollRangeToVisible(NSRange::new(0, 0));
    pump(Duration::from_millis(40));
    let before = suggestion.show(" verder", &around());
    field.scrollRangeToVisible(NSRange::new(text.len(), 0));
    pump(Duration::from_millis(40));
    let around = around();
    let after = suggestion.show(" verder", &around);
    check("a cursor that is scrolled away has none", before && !after && around.caret.is_none(), (before, after));
}

/// The panel takes nothing, and the keys are only there with it.
fn lives_and_goes() {
    let field = Field::new(true, main_thread());
    let _window = window(&field);
    let (suggestion, keys, [all, word]) = suggestion();
    let panel = suggestion.panel();
    let behavior = panel.collectionBehavior();
    let is_right = !panel.canBecomeKeyWindow()
        && !panel.canBecomeMainWindow()
        && panel.ignoresMouseEvents()
        && panel.styleMask().contains(NSWindowStyleMask::NonactivatingPanel)
        && !panel.hidesOnDeactivate()
        && behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces)
        && behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary);
    check("it takes no focus and no clicks, and joins every Space", is_right, behavior);

    let ink = || Picture::of(&panel.contentView().expect("its view")).pixels().iter().any(|pixel| pixel[3] > 0);
    field.start(Manner::Takes, "Dit is", 6, 0);
    let is_shown = suggestion.show(" een voorstel", &around());
    let is_right = is_shown && ink() && *keys.on.borrow() == [all, word];
    check("its keys come with it", is_right, keys.on.borrow().len());
    let early = suggestion.pressed(all, Press::Down);
    let is_right = early.is_none() && *keys.typed.borrow() == [all] && keys.on.borrow().is_empty();
    check("a Tab from before it could be seen goes to the app", is_right, early);
    pump(Duration::from_millis(320));
    suggestion.show(" een voorstel", &around());
    let taken = suggestion.pressed(word, Press::Down);
    check("the second key takes a word", taken.as_ref().is_some_and(|taken| taken.take == Take::Word), &taken);
    suggestion.pressed(word, Press::Up);
    suggestion.give_back(taken.expect("a press"));
    check("a press that couldn't be used goes to the app", *keys.typed.borrow() == [all, word], ());

    pump(Duration::from_millis(320));
    suggestion.show(" een voorstel", &around());
    field.setSelectedRange(NSRange::new(0, 3));
    let is_shown = suggestion.show(" een voorstel", &around());
    let is_right = !is_shown && !ink() && keys.on.borrow().is_empty();
    check("with a selection it is gone, and its keys too", is_right, is_shown);
    field.setSelectedRange(NSRange::new(6, 0));
    suggestion.show(" een voorstel", &around());
    suggestion.hide();
    check("hidden is gone at once", !ink() && keys.on.borrow().is_empty(), ());
    check("a test never shows it on the screen", !panel.isVisible(), ());
}

/// Pictures of our own windows with a suggestion in them, light and dark, for a person to look at.
pub fn capture(folder: &str) {
    /// How much of each window is in the picture. The rest is empty.
    const ROW: f64 = 80.;
    start_app();
    set_scene(|_| false);
    let mtm = main_thread();
    // SAFETY: constants of AppKit.
    let looks = unsafe { [("light", NSAppearanceNameAqua), ("dark", NSAppearanceNameDarkAqua)] };
    for (look, name) in looks {
        let field = Field::new(true, mtm);
        let window = window(&field);
        window.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        field.setTextColor(Some(&NSColor::textColor()));
        let page = window.contentView().expect("a page");
        let whole = Picture::empty(NSSize::new(SIZE.width, ROW * CASES.len() as f64));
        // From the top down, because each window covers the empty part of the one above it.
        for (row, Case { name, font: (font, size), manner, before, text }) in CASES.into_iter().enumerate() {
            field.setFont(NSFont::fontWithName_size(&NSString::from_str(font), size).as_deref());
            field.start(manner, before, before.encode_utf16().count(), 0);
            let (suggestion, ..) = suggestion();
            check(&format!("{look}, {name}"), suggestion.show(text, &around()), around().writing.map(|it| it.size));
            let panel = suggestion.panel();
            let ghost = Picture::of(&panel.contentView().expect("its view"));
            let (inside, outside) = (panel.frame().origin, window.frame().origin);
            let bottom = ROW * (CASES.len() - row) as f64 - SIZE.height;
            NSGraphicsContext::saveGraphicsState_class();
            let canvas = NSGraphicsContext::graphicsContextWithBitmapImageRep(&whole.bitmap);
            NSGraphicsContext::setCurrentContext(canvas.as_deref());
            Picture::of(&page).draw_at(NSPoint::new(0., bottom));
            ghost.draw_at(NSPoint::new(inside.x - outside.x, inside.y - outside.y + bottom));
            NSGraphicsContext::restoreGraphicsState_class();
        }
        let options = objc2_foundation::NSDictionary::new();
        // SAFETY: a PNG needs no options.
        let png = unsafe { whole.bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &options) };
        std::fs::write(format!("{folder}/{look}.png"), png.expect("a PNG").to_vec()).expect("a folder to write in");
    }
}

/// From the last letter to the first grey one, with a real model and a field in another process. Name the model's file.
pub fn speed(model: &str) {
    start_app();
    let (other, app) = Other::start();
    set_scene(|_| false);
    change_scene(|scene| scene.front = Some(app.clone()));
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let _inside = runtime.enter();
    let opening = async {
        let folder = std::env::temp_dir();
        let llama = Llama { model: model.into(), adapter: None, context: 4096, running: vec![], start: true, folder };
        llama.open(&Tools::read().await).await.unwrap_or_else(|error| panic!("{error}"))
    };
    let model = runtime.block_on(opening);

    let (send, reads) = mpsc::channel();
    let front = app.clone();
    let _watch = FieldWatch::with_front_app(
        move || Some(front.clone()),
        |_| true,
        move || {
            let around = Destination::with_hands(hands()).and_then(|place| place.around());
            let _ = send.send(around.ok());
        },
    );
    other.tell("takes Een");
    pump(Duration::from_secs(1));
    let (suggestion, ..) = suggestion();
    // How long it takes until this text is read here, without waiting on anything else.
    let read = |end: &str| loop {
        pump(Duration::from_millis(1));
        while let Ok(around) = reads.try_recv() {
            if let Some(around) = around.filter(|around: &Around| around.before.ends_with(end)) {
                return around;
            }
        }
    };
    let ask = |model: &Model, around: &Around| {
        let prompt = prompt(&PromptSettings::default(), &Context::default(), &around.before, &around.after);
        model.ask(Request { prompt: Prompt::Continue(prompt), max_tokens: MAX_TOKENS })
    };
    let show = |mut reply: Reply, around: &Around| {
        let mut raw = String::new();
        loop {
            match runtime.block_on(reply.next()) {
                Some(Event::Text(text)) => raw += &text,
                _ => return false,
            }
            let text = clean(&raw, false, &around.before, &[], Style::Base);
            if !text.trim().is_empty() && suggestion.show(&text, around) {
                return true;
            }
        }
    };
    // The field, the wait, and the model with the drawing, in milliseconds.
    let one = |text: &str| {
        let started = Instant::now();
        other.tell(&format!("type {text}"));
        let around = read(text);
        let noticed = started.elapsed();
        pump(PAUSE);
        let asked = Instant::now();
        let is_shown = show(ask(&model, &around), &around);
        (is_shown, [noticed, asked.elapsed(), started.elapsed()].map(|time| time.as_millis()))
    };
    let report = |name: &str, (is_shown, [noticed, model, all]): (bool, [u128; 3])| {
        let shown = if is_shown { "shown" } else { "nothing to show" };
        println!(
            "{name}: {all} ms ({noticed} until it was read, {} of waiting, {model} for the model), {shown}",
            PAUSE.as_millis()
        );
        all
    };
    report("the first question", one(" mooie dag begint met"));
    let mut times = Vec::new();
    for text in [" een", " kop", " koffie", " en", " daarna", " ga", " ik", " naar", " het", " werk", " omdat", " ik"] {
        times.push(report("a next word", one(text)));
        pump(Duration::from_millis(150));
    }
    times.sort();
    println!("middle {} ms, slowest {} ms", times[times.len() / 2], times[times.len() - 1]);
    let mut times = Vec::new();
    for text in [" daar", " vandaag", " moet", " zijn", " voor", " de", " vergadering", " van"] {
        // A question is under way when the next word comes.
        let around = read_now();
        let old = ask(&model, &around);
        pump(Duration::from_millis(20));
        let started = Instant::now();
        drop(old);
        let (is_shown, mut time) = one(text);
        time[2] = started.elapsed().as_millis();
        times.push(report("a next word during a question", (is_shown, time)));
    }
    times.sort();
    println!("middle {} ms, slowest {} ms", times[times.len() / 2], times[times.len() - 1]);
    // A change in the middle of a long letter, so that nothing of it was read by the model before.
    let long =
        "Beste Anna, bedankt voor je bericht van gisteren. We hebben er met het hele team naar gekeken. ".repeat(14);
    other.tell(&format!("end {long}"));
    pump(Duration::from_millis(300));
    report("the first question in a long letter", one("Daarom stellen we"));
    report("the next one there", one(" voor om"));
}

/// How long it takes to find a field of another app, to read it, and to look right before a write whether all is the same.
pub fn reads() {
    start_app();
    let (other, app) = Other::start();
    set_scene(|_| false);
    change_scene(|scene| scene.front = Some(app));
    other.tell(&format!("takes {}", "Beste Anna, bedankt voor je bericht van gisteren. ".repeat(60)));
    pump(Duration::from_secs(1));
    let mut times = elsewhere(|| {
        let one = |_| {
            let began = Instant::now();
            let mut place = fixed();
            let found = began.elapsed();
            let around = place.around().expect("a readable field");
            let read = began.elapsed();
            place.only_beside(&around);
            place.check().expect("the same place");
            [found, read - found, began.elapsed() - read].map(|time| time.as_micros())
        };
        (0..300).map(one).collect::<Vec<_>>()
    });
    for (index, name) in ["found", "read", "checked"].into_iter().enumerate() {
        times.sort_by_key(|times| times[index]);
        let at = |part: usize| times[times.len() * part / 10][index];
        println!("{name}: half within {} µs, 9 of 10 within {} µs", at(5), at(9));
    }
}

fn read_now() -> Around {
    elsewhere(|| fixed().around().expect("a readable field"))
}
