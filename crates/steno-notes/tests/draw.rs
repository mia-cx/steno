//! Measures how good the whiteboards are that a real model makes over a Harness, on the made-up conversations in `boards/`:
//!
//! ```sh
//! STENO_TEST_HARNESS=claude STENO_TEST_MODEL=haiku STENO_TEST_KEEP=/tmp/boards \
//!     scripts/cargo test -p steno-notes --test draw -- --ignored --nocapture
//! ```
//!
//! - `STENO_TEST_HARNESS` is `claude` or `codex`, and `STENO_TEST_MODEL` one of its models.
//! - `STENO_TEST_CALLS=nl,mixed` takes only the conversations with one of these in their name. The prompt was written with
//!   the `practice` ones in view, so they don't count.
//! - `STENO_TEST_KEEP=folder` writes the `.canvas` files there. `scripts/canvas-picture` draws them.
//!
//! The board starts halfway the conversation, is brought up to date at the end, and then checked against all of it.
//!
//! A conversation starts with what its board should hold. `box a: words` is a box with one of these words, `arrow a>b` goes
//! from one box to another, and `group a b: words` holds these boxes. `maybe` boxes are fine to have and fine to miss.
//! `gone` is what the speakers dropped. The owner throws away the box with a word of `removes` before the last pass, and it
//! has to stay away. Those two and everything else are made up.

use std::{collections::HashMap, env, fmt, fs, ops::AddAssign, path::Path};

use serde_json::Value;
use steno_core::{
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Notes, Request, Said, Whiteboard};
use steno_text::{Harness, Task, Tools};

const ASKED: &str = "a drawing of what we talked about";

#[derive(Default, Clone, Copy)]
struct Score {
    /// Right, missing and made up.
    boxes: [usize; 3],
    arrows: [usize; 3],
    turned_around: usize,
    groups: [usize; 3],
    requests: usize,
}

struct Model {
    harness: Harness,
    name: Option<String>,
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a Harness"]
async fn measure() {
    let tools = Tools::new(env::var_os("PATH").unwrap_or_default());
    let harness = match env::var("STENO_TEST_HARNESS").expect("STENO_TEST_HARNESS").as_str() {
        "claude" => Harness::claude(&tools),
        "codex" => Harness::codex(&tools),
        other => panic!("{other}"),
    };
    let model = Model { harness: harness.unwrap(), name: env::var("STENO_TEST_MODEL").ok() };
    let only = env::var("STENO_TEST_CALLS").unwrap_or_default();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/boards");
    let mut files: Vec<_> = fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()).collect();
    files.sort();
    let (mut during, mut after) = (Score::default(), Score::default());
    for file in files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        if !only.split(',').any(|only| name.contains(only)) {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        let (expected, talk) = text.split_once("---\n").unwrap();
        let [live, last] = model.draw(&name, expected, talk).await;
        if !name.starts_with("practice") {
            during += live;
            after += last;
        }
    }
    println!("\nwithout practice, during the Call: {during}\nwithout practice, after the Call:  {after}");
}

impl Model {
    async fn draw(&self, name: &str, expected: &str, talk: &str) -> [Score; 2] {
        let turn = |(number, line): (usize, &'_ str)| {
            let (speaker, text) = line.split_once(": ").unwrap();
            let turn = TurnId { source: SourceId(0), number: number as u32 };
            (turn, number as u64, speaker.to_owned(), text.to_owned())
        };
        let turns: Vec<_> = talk.lines().enumerate().map(turn).collect();
        let turns = turns.iter().map(|(turn, start, speaker, text)| Said { turn: *turn, start: *start, speaker, text });
        let (turns, lists, notes) = (turns.collect::<Vec<_>>(), WordLists::default(), Notes::default());
        let (mut board, mut requests) = (Whiteboard::new(ASKED), 0);
        let mut scores = Vec::new();
        for (step, count) in [turns.len() / 2, turns.len(), turns.len()].into_iter().enumerate() {
            if step == 2 {
                let words = expected.lines().find_map(|line| line.strip_prefix("removes: "));
                words.into_iter().for_each(|words| throw_away(&mut board, words));
                board.read_again();
            }
            let call = Call { turns: &turns[..count], lists: &lists, language: None, room: 4096 };
            while let Some(request) = board.next(&call, &notes) {
                let answer = self.ask(&request).await;
                requests += 1;
                if env::var_os("STENO_TEST_SHOW").is_some() {
                    println!("----\n{}\n> {answer}", request.text);
                }
                board.take(&request, &answer).unwrap_or_else(|error| println!("{error}: {answer}"));
            }
            let canvas = board.canvas(str::to_owned);
            if let Ok(folder) = env::var("STENO_TEST_KEEP") {
                fs::write(Path::new(&folder).join(format!("{name}-{}.canvas", step + 1)), &canvas).unwrap();
            }
            if step > 0 {
                println!("== {name}, {}", if step == 1 { "during" } else { "after" });
                let score = Score { requests, ..score(expected, &serde_json::from_str(&canvas).unwrap(), step == 2) };
                println!("{score}");
                scores.push(score);
                requests = 0;
            }
        }
        scores.try_into().unwrap_or_else(|_| unreachable!())
    }

    /// The same words around a request as in the app.
    async fn ask(&self, Request { system, text, schema, .. }: &Request) -> String {
        let folder = env::temp_dir().join(format!("steno-draw-{}", std::process::id()));
        let [project, drafts] = ["project", "drafts"].map(|name| folder.join(name));
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&drafts).unwrap();
        let schema = schema.as_ref().unwrap();
        let how = format!("Answer with nothing but JSON that follows this schema:\n{schema}");
        let prompt = format!("{system}\n\nUse no tools and write no files. {how}\n\n{text}");
        let task = Task { prompt, project, drafts, model: self.name.clone(), conversation: None };
        let answer = self.harness.ask(task).finish().await.unwrap_or_else(|error| panic!("{error}"));
        fs::remove_dir_all(folder).unwrap();
        answer.text
    }
}

/// What the owner does to every box with one of these words.
fn throw_away(board: &mut Whiteboard, words: &str) {
    let mut canvas: Value = serde_json::from_str(&board.canvas(str::to_owned)).unwrap();
    let has_words = |node: &mut Value| fits(node["text"].as_str().unwrap_or_default(), words);
    let gone: Vec<_> = canvas["nodes"].as_array_mut().unwrap().extract_if(.., has_words).collect();
    let is_at = |edge: &Value| gone.iter().any(|node| edge["fromNode"] == node["id"] || edge["toNode"] == node["id"]);
    canvas["edges"].as_array_mut().unwrap().retain(|edge| !is_at(edge));
    println!("the owner throws away {} box", gone.len());
    board.edit(&canvas.to_string(), str::to_owned).unwrap();
}

/// Whether a text has one of these words.
fn fits(text: &str, words: &str) -> bool {
    let text = text.to_lowercase();
    words.split('|').any(|word| text.contains(word))
}

fn score(expected: &str, canvas: &Value, is_last: bool) -> Score {
    let mut score = Score::default();
    let lines: Vec<_> = expected.lines().map(|line| line.split_once(": ").unwrap_or((line, ""))).collect();
    let all = |what: &str| canvas[what].as_array().unwrap();
    let text = |node: &Value| node["text"].as_str().or(node["label"].as_str()).unwrap_or_default().to_owned();
    // Which box of the expected ones each box is, or `maybe`.
    let mut names = HashMap::new();
    let mut found = Vec::new();
    for node in all("nodes").iter().filter(|node| node["type"] == "text") {
        let text = text(node);
        let is = |kind: &str| {
            let is_free = |name: &str| !found.contains(&name.to_owned());
            let mut lines = lines.iter().filter(|(name, _)| name.starts_with(kind));
            lines.find(|(name, words)| is_free(name) && fits(&text, words)).map(|(name, _)| (*name).to_owned())
        };
        // Before the owner throws it away, it is fine.
        let gone = if is_last { is("gone").or_else(|| is("removes")) } else { is("gone") };
        let maybe = is("maybe").or_else(|| is("removes"));
        let (verdict, name) = match (gone, is("box "), maybe) {
            (Some(_), _, _) => ("GONE", ""),
            (None, Some(name), _) => {
                found.push(name.clone());
                names.insert(node["id"].clone(), name[4..].to_owned());
                ("right", "")
            }
            (None, None, Some(_)) => ("maybe", "maybe"),
            _ => ("MADE UP", ""),
        };
        if name == "maybe" {
            names.insert(node["id"].clone(), "maybe".into());
        }
        score.boxes[0] += usize::from(verdict == "right");
        score.boxes[2] += usize::from(verdict == "GONE" || verdict == "MADE UP");
        println!("{verdict:10}{text}");
    }
    for (name, words) in lines.iter().filter(|(name, _)| name.starts_with("box ") && !found.contains(&(*name).into())) {
        score.boxes[1] += 1;
        println!("MISSING   {name}: {words}");
    }

    let mut wanted: Vec<_> = lines.iter().filter_map(|(line, _)| line.strip_prefix("arrow ")).collect();
    let of_id = |id: &Value| text(all("nodes").iter().find(|node| node["id"] == *id).unwrap());
    for edge in all("edges") {
        let [from, to] = ["fromNode", "toNode"].map(|end| names.get(&edge[end]).map_or("?", String::as_str));
        let verdict = if let Some(at) = wanted.iter().position(|arrow| *arrow == format!("{from}>{to}")) {
            wanted.remove(at);
            score.arrows[0] += 1;
            "right"
        } else if wanted.contains(&format!("{to}>{from}").as_str()) {
            score.turned_around += 1;
            "TURNED"
        } else if from == "maybe" || to == "maybe" {
            "maybe"
        } else {
            score.arrows[2] += 1;
            "MADE UP"
        };
        let label = edge["label"].as_str().unwrap_or_default();
        println!("{verdict:10}{} > {}: {label}", of_id(&edge["fromNode"]), of_id(&edge["toNode"]));
    }
    score.arrows[1] = wanted.len();
    wanted.iter().for_each(|arrow| println!("MISSING   {arrow}"));

    let groups: Vec<_> = lines.iter().filter_map(|(name, words)| Some((name.strip_prefix("group ")?, words))).collect();
    let place = |node: &Value| ["x", "y", "width", "height"].map(|field| node[field].as_i64().unwrap());
    let mut right = 0;
    for group in all("nodes").iter().filter(|node| node["type"] == "group") {
        let [x, y, width, height] = place(group);
        let is_in = |node: &&Value| {
            let [left, top, ..] = place(node);
            node["type"] == "text" && (x..x + width).contains(&left) && (y..y + height).contains(&top)
        };
        let inside = all("nodes").iter().filter(is_in);
        let mut inside: Vec<_> = inside.map(|node| names.get(&node["id"]).map_or("?", String::as_str)).collect();
        inside.retain(|name| *name != "maybe");
        inside.sort_unstable();
        let is_right = groups.iter().any(|(boxes, words)| fits(&text(group), words) && *boxes == inside.join(" "));
        right += usize::from(is_right);
        println!("{}[{}] {}", if is_right { "right     " } else { "MADE UP   " }, text(group), inside.join(" "));
        score.groups[2] += usize::from(!is_right);
    }
    (score.groups[0], score.groups[1]) = (right, groups.len().saturating_sub(right));
    score
}

impl AddAssign for Score {
    fn add_assign(&mut self, other: Self) {
        for at in 0..3 {
            self.boxes[at] += other.boxes[at];
            self.arrows[at] += other.arrows[at];
            self.groups[at] += other.groups[at];
        }
        self.turned_around += other.turned_around;
        self.requests += other.requests;
    }
}

impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self { boxes, arrows, turned_around, groups, requests } = self;
        let parts =
            |[right, missing, made_up]: &[usize; 3]| format!("{right} right, {missing} missing, {made_up} made up");
        let (boxes, arrows, groups) = (parts(boxes), parts(arrows), parts(groups));
        write!(f, "boxes {boxes}; arrows {arrows}, {turned_around} turned around; groups {groups}; {requests} requests")
    }
}
