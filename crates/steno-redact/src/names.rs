//! Finds the names of people in ordinary sentences, by which first and last names there are and what's around them.

use std::{collections::HashMap, sync::LazyLock};

use regex::Regex;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::text::{END, Span, find_all, regex};

// What a word can be, as bits. The first three are in `names.bin`.
const GIVEN: u16 = 1;
const FAMILY: u16 = 1 << 1;
/// A name that's an ordinary word too.
const ORDINARY: u16 = 1 << 2;
const NEVER: u16 = 1 << 3;
const ELSEWHERE: u16 = 1 << 4;
const GREETING: u16 = 1 << 5;
const ROLE: u16 = 1 << 6;
const PARTICLE: u16 = 1 << 7;
const FIRST_PARTICLE: u16 = 1 << 8;
const ORGANISATION: u16 = 1 << 9;

const WORDS: [(u16, &str); 7] = [
    // Not a name, whatever it's next to: what people write about, and what they start a sentence with.
    (
        NEVER,
        "\
aan account accounts achternaam activiteit admin administratie advies afdeling afspraak agenda algemeen alle \
alleen als applicatie arbodienst archief arts autorisatie avond bedrijf beheer beheerder bericht beste bestuur \
bij bijlage board bug call campus cc center centrum change client code collega commissie computer contact dag \
dank dashboard dat datum de demo deze dienst directie dit doc document dossier download een email europa europe \
export factuur feedback fonds formulier foto fout functie gebouw gebruiker gebruikers geen gemeente \
gezondheidszorg goedemiddag goedemorgen goedenavond goedendag graag groep groet groeten group hallo hartelijk \
heer help helpdesk het hier hoe hoi holding hotel hr huisarts huis ict ik import in incident info informatie \
inlog inloggen installatie instituut intern international is ja jullie kamer kan kantoor klant klanten knop \
koppeling kunnen laptop lijst link locatie login mail manager management map medewerker medewerkers meer melding \
menu met mevrouw mfa mijn module monitor morgen muis na naam nederland nederlandse nee netwerk niet nieuw nieuwe \
noord nu of om omgeving online onderwerp onze ook oost op opleiding optie organisatie over overzicht pagina \
partner patient per personeel personeelszaken planning po politie portaal portal post praktijk printer probleem \
problemen proces product project provincie rapport reactie recht regio rode sale sales scherm school \
secretariaat server service services servicedesk sinds site software staf start status stichting storing straat \
support systeem tablet te team teams technisch telefoon test ticket toegang training tussen uit universiteit \
update uw van vanaf vandaag veld verpleging versie verzoek verzuim via voor voornaam vraag vragen waarom \
wachtwoord wanneer wat we web website wel welke werk werknemer west wie wifi wij wijziging wil wilt with you \
your ziekenhuis ziekmelding betermelding zie zo zorg zuid the this that an and are at by can for from has have \
how if it my new no not or please our to what when where why will elke into aren brede ties active directory \
primary direct zero line gui default global local public private remote shared single multi open full smart dear \
hello hi hey kind regards thanks user users office desk city park street bank press media music radio academy \
college university hospital clinic foundation church club dokter docent directeur voorzitter museum theater \
bibliotheek kerk instelling klinik maandag dinsdag woensdag donderdag vrijdag zaterdag zondag januari februari \
maart april mei juni juli augustus september oktober november december january february march may june july \
august october monday tuesday wednesday thursday friday saturday sunday excel word powerpoint access edge \
explorer reader cloud drive store meet drives surface mobile desktop phone app apps plus pro premium business \
enterprise standard basic studio visual power exchange pay key keys lock id identity security hub flow forms \
planner bv nv vof ltd gmbh inc",
    ),
    // Products, companies and places that are also a name.
    (
        ELSEWHERE,
        "\
adobe alexa amazon android apache apple asana atlas aurora azure bing brother canon cisco citrix claude copilot \
cortana dell docker epson exact firefox ford fortinet gemini google java jabra jira kafka lenovo linux logitech \
lotus maya microsoft mozilla norton nokia notion oracle philips python ricoh safari salesforce samsung sap \
siemens siri skype slack snowflake sony spotify symantec teamviewer tesla topdesk toshiba trello ubuntu unity \
vista windows xerox yahoo youtube zoom alkmaar almelo almere amersfoort amstelveen amsterdam antwerpen apeldoorn \
arnhem assen bergen breda brugge brussel delft deventer doetinchem dordrecht ede eindhoven emmen enschede gent \
gouda groningen haarlem heerenveen heerlen helmond hengelo hilversum hoorn houten leeuwarden leiden leuven \
lelystad maastricht middelburg nijmegen oss purmerend roermond roosendaal rotterdam schiedam sittard terneuzen \
tiel tilburg utrecht veenendaal venlo venray vlaardingen vlissingen weert zaandam zaanstad zeist zoetermeer \
zutphen zwolle drenthe flevoland friesland gelderland limburg overijssel zeeland brabant holland belgie \
duitsland engeland frankrijk spanje italie turkije marokko suriname curacao aruba england france germany spain \
italy turkey india china japan israel jordan georgia berlin boston cairo chelsea dallas denver dublin florence \
geneva houston jakarta kaapstad lima lisbon london lyon madison madrid manchester memphis milan milano moscow \
munich orlando oslo paris parijs phoenix praag rome sofia sydney vancouver verona victoria vienna warsaw \
washington corona covid delta omega sigma alfa beta mercedes porsche renault peugeot audi opel volvo christus \
maria-hemelvaart kerst pasen islam",
    ),
    // Who somebody writes to or thanks: one name is enough behind these.
    (
        GREETING,
        "beste hoi hallo hey hi hello dear geachte lieve goedemorgen goedemiddag goedenavond goedendag dag groet groeten groetjes gr \
mvg regards bedankt dank thanks cc attn tav liebe lieber hola bonjour cher chere salut ciao",
    ),
    // What a person is, or what happened to them: two words with a capital are enough behind these.
    (
        ROLE,
        "\
medewerker medewerkster werknemer werkneemster collega gebruiker client clienten patient bewoner melder \
aanvrager leidinggevende teamleider contactpersoon mentor stagiair stagiaire vervanger opvolger casemanager arts \
bedrijfsarts huisarts behandelaar ziekmelding ziekmelden ziekgemeld betermelding betermelden betergemeld \
hersteldmelding afwezigheid verzuim verzuimmelding verlof zwangerschapsverlof uitdienst indienst namens employee \
user colleague manager caller requester mitarbeiter mitarbeiterin kollege kollegin nutzer patientin",
    ),
    (PARTICLE, "van von de den der 't ten ter te la le du di da dos el al bin ben ibn"),
    // Last names that start with one of these count by themselves.
    (FIRST_PARTICLE, "van von de den der ten ter te el al la le di"),
    // Behind or in front of a name these make it that of an organisation or a building.
    (
        ORGANISATION,
        "\
ziekenhuis kinderziekenhuis universiteit hogeschool kliniek stichting foundation fonds instituut museum school \
basisschool lyceum college bibliotheek hospital university institute zaal gebouw straat laan bakkerij firma \
vereniging hotel restaurant apotheek vergaderzaal koninklijke sint st prins prinses koning koningin genootschap \
maatschappij schouwburg",
    ),
];

/// The names there are, without accents or capitals, and the words above.
///
/// `names.bin` has every name in alphabetical order. A byte from 128 on starts one: three bits for what it is, and four
/// for how many letters it has in common with the name before it. The rest of its letters follow. `names.py` makes it.
static KNOWN: LazyLock<HashMap<Box<str>, u16>> = LazyLock::new(|| {
    let mut known = HashMap::with_capacity(45_000);
    let mut name = String::new();
    let mut packed = include_bytes!("names.bin").iter().peekable();
    while let Some(head) = packed.next() {
        name.truncate(usize::from(head & 15));
        while let Some(letter) = packed.next_if(|byte| byte.is_ascii()) {
            name.push(char::from(*letter));
        }
        known.insert(name.as_str().into(), u16::from(head >> 4 & 7));
    }
    for (kind, words) in WORDS {
        for word in words.split(' ') {
            *known.entry(word.into()).or_default() |= kind;
        }
    }
    known
});

fn kinds_of(word: &str) -> u16 {
    KNOWN.get(word).copied().unwrap_or_default()
}

/// A word without accents or capitals.
fn fold(word: &str) -> String {
    if word.is_ascii() {
        return word.to_ascii_lowercase();
    }
    let mut folded = String::new();
    for character in word.nfd().filter(|character| !is_combining_mark(*character)).flat_map(char::to_lowercase) {
        match character {
            '’' => folded.push('\''),
            'ø' => folded.push('o'),
            'ł' => folded.push('l'),
            'đ' | 'ð' => folded.push('d'),
            'ħ' => folded.push('h'),
            'ı' => folded.push('i'),
            'ə' => folded.push('e'),
            'ß' => folded.push_str("ss"),
            'æ' => folded.push_str("ae"),
            'œ' => folded.push_str("oe"),
            'þ' => folded.push_str("th"),
            _ => folded.push(character),
        }
    }
    folded
}

/// A word of a text, and what kind of name it can be.
struct Word<'a> {
    start: usize,
    end: usize,
    /// The text between it and the word before.
    before: &'a str,
    /// How many letters it has.
    length: usize,
    kinds: u16,
    /// Capitals only is how people write abbreviations, and how some write names.
    capital: bool,
    shouted: bool,
    /// Whether it's more likely a product or a place, or can't be a name at all.
    barred: bool,
    given: bool,
    family: bool,
}

impl Word<'_> {
    fn is(&self, kind: u16) -> bool {
        self.kinds & kind != 0
    }
}

fn words_of(text: &str) -> Vec<Word<'_>> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"\p{L}[\p{L}\p{M}]*(?:['’-]\p{L}[\p{L}\p{M}]*)*|['’]t"));
    let mut words: Vec<Word> = Vec::new();
    for found in WORD.find_iter(text) {
        if !stands_alone(text, found.range()) {
            continue;
        }
        let word = found.as_str();
        let word = ["'s", "'S", "’s", "’S"].iter().find_map(|end| word.strip_suffix(end)).unwrap_or(word);
        let lower = fold(word);
        let kinds = kinds_of(&lower);
        let (has_capital, has_small) = (word.contains(char::is_uppercase), word.contains(char::is_lowercase));
        let barred = kinds & PARTICLE == 0 && kinds & (NEVER | ELSEWHERE) != 0;
        let (mut given, mut family) = (kinds & GIVEN != 0, kinds & FAMILY != 0);
        // "Anne-Marie", but not "Per-user".
        let pieces: Vec<_> = lower.split('-').map(|piece| (piece.len() > 2, kinds_of(piece))).collect();
        let mut starts = word.split('-').skip(1).map(|piece| piece.starts_with(char::is_lowercase));
        if pieces.len() > 1 && !(has_capital && starts.any(|small| small)) {
            let (long, first) = pieces[0];
            given |= long && first & (GIVEN | ORDINARY | NEVER) == GIVEN;
            family |= pieces.iter().any(|(long, kinds)| *long && kinds & FAMILY != 0)
                && !pieces.iter().any(|(_, kinds)| kinds & NEVER != 0);
        }
        let length = lower.chars().count();
        words.push(Word {
            start: found.start(),
            end: found.start() + word.len(),
            before: words.last().map_or("\n", |last| &text[last.end..found.start()]),
            length,
            kinds,
            capital: word.starts_with(char::is_uppercase) && has_small,
            shouted: length > 2 && !has_small,
            barred,
            given: given && kinds & NEVER == 0,
            family: family && !barred,
        });
    }
    words
}

/// Whether a word isn't a part of an address, link, path, code or file name.
fn stands_alone(text: &str, word: Span) -> bool {
    let mut before = text[..word.start].chars();
    let mut after = text[word.end..].chars();
    let (before, after, then) = (before.next_back(), after.next(), after.next());
    let is_letter = |character: char| character.is_alphanumeric() || is_combining_mark(character);
    let word = &text[word];
    if word.starts_with(['\'', '’']) {
        return matches!(before, Some(' ' | '(')) && after == Some(' ');
    }
    let starts = match before {
        Some('.') => !word.starts_with(char::is_lowercase),
        // Something like "l'Oréal" is one word.
        Some('\'' | '’') => word.chars().take(3).filter(|character| character.is_alphabetic()).count() < 3,
        Some(before) => !is_letter(before) && !r"@/\_#&=-".contains(before),
        None => true,
    };
    starts
        && match after {
            Some('.') => !then.is_some_and(char::is_lowercase),
            Some('\'' | '’' | '-') => !then.is_some_and(char::is_alphanumeric),
            Some(after) => !is_letter(after) && !r"@/\_".contains(after),
            None => true,
        }
}

/// Finds names in sentences. A first name in front of a word with a capital is one, and so is anything with a capital
/// in front of a last name. By itself, a first name can't have another meaning. Without capitals both the first and
/// the last name have to be known.
fn in_sentences(text: &str) -> Vec<Span> {
    // Something behind a name that makes it a company.
    static LEGAL_FORM: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?i)^[ ,]{1,2}(?:B\.? ?V|N\.? ?V|V\.?O\.?F|C\.?V|Ltd|GmbH|Inc|LLC|SA|Holding|Groep|Group|Advies|Advocaten|Accountants|Bouw|Transport|Zorg|Zn|en Zn|& )(?:[^\p{L}]|$)",
        )
    });
    const MOST_WORDS: usize = 5;
    let words = words_of(text);
    let is_joined = |at: usize| {
        let word: Option<&Word> = words.get(at);
        // Behind initials there's a dot.
        word.is_some_and(|word| word.before == " " || matches!(word.before, "." | ". ") && words[at - 1].length <= 2)
    };
    let mut found = Vec::new();
    let mut following = 0;
    while following < words.len() {
        let at = following;
        following += 1;
        let word = &words[at];
        let unusable = if word.is(PARTICLE) {
            !word.is(FIRST_PARTICLE) || !is_joined(at + 1)
        } else {
            word.barred && !word.given || !word.capital && !word.given
        };
        if unusable {
            continue;
        }
        // The words of what can be one name from here: `last` is the last with a capital, or of a known name without.
        let (mut last, mut count) = (at, 0);
        // Whether there's a last name in it, and whether that can't be anything else.
        let (mut evidence, mut sure) = (false, false);
        let mut lower = !word.capital;
        for next in at.. {
            if count == MOST_WORDS || next > at && (!is_joined(next) || words[next].barred) {
                break;
            }
            let part = &words[next];
            if part.is(PARTICLE) {
                if next - last > 3 {
                    break;
                }
                continue;
            }
            let initial = part.length == 1;
            let known = (lower || part.shouted) && (part.family || part.given);
            if !(part.capital || initial && next > at || known) {
                break;
            }
            if next > at {
                if part.family && !initial {
                    evidence = true;
                    sure |= !part.is(ORDINARY);
                }
                let particles = words[at + 1..next].iter().rev().take_while(|word| word.is(PARTICLE)).count();
                if particles > 0
                    && !initial
                    && kinds_of(&fold(&text[words[next - particles].start..part.end])) & FAMILY != 0
                {
                    (evidence, sure) = (true, true);
                }
                lower &= !part.capital;
            }
            if !initial {
                last = next;
            }
            count += 1;
        }
        let end = &words[last];
        let whole = word.start..end.end;
        let is_company = LEGAL_FORM.is_match(&text[end.end..]);
        let previous = at.checked_sub(1).map(|previous| &words[previous]);
        if word.is(PARTICLE) {
            // "De Vries" and "van der Berg", by itself.
            let is_known = kinds_of(&fold(&text[whole.clone()])) & FAMILY != 0;
            if last > at && end.capital && is_known && !end.is(ELSEWHERE) && !is_company {
                found.push(whole);
                following = last + 1;
            }
            continue;
        }
        let is_building = previous.is_some_and(|previous| previous.is(ORGANISATION)) && is_joined(at)
            || is_joined(last + 1) && words[last + 1].is(ORGANISATION);
        if is_company || is_building {
            following = last + 1;
            continue;
        }
        let follows = |kind| {
            let near = matches!(word.before, " " | ":" | "," | ": " | ", " | " :" | " ,");
            near && previous.is_some_and(|previous| previous.is(kind))
        };
        // Mark is a word too, so that needs a last name behind it.
        let clear = word.given && !word.is(ORDINARY) && !word.barred;
        let is_name = match (word.capital, last > at) {
            (true, true) => clear || word.given && evidence || sure || follows(ROLE),
            (true, false) => {
                clear && word.length > 2
                    || follows(GREETING) && !word.barred
                    || follows(ROLE) && word.family && !word.is(ORDINARY)
            }
            (false, true) => clear && evidence && (!word.shouted || end.shouted || end.capital),
            (false, false) => clear && (word.length > 3 || word.length > 2 && (word.shouted || follows(GREETING))),
        };
        // "Jansen, Pieter"
        let turned = words.get(at + 1).filter(|next| {
            word.capital
                && last == at
                && word.family
                && next.before == ", "
                && next.capital
                && next.given
                && !next.barred
        });
        if let Some(first_name) = turned {
            found.push(word.start..first_name.end);
            following = at + 2;
        } else if is_name {
            found.push(whole);
            following = last + 1;
        }
    }
    found
}

/// Finds names by the initials, title or introduction in front of them: "M.M. Mann", "mevrouw Mann", "my name is".
fn introduced(text: &str) -> Vec<Span> {
    static INTRODUCED: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        let word = r"(?:\p{Lu}|[dDlLO]['’]\p{Lu})[\p{L}\p{M}'’]+(?:-[\p{L}\p{M}'’]+){0,2}";
        let particle = "(?i:van|von|de|den|der|het|'t|ten|ter|te|la|le|du|di|da|dos|el|al|bin|ben)";
        let initial = r"(?:\p{Lu}\p{Ll}?\.[ -]?)";
        let surname = format!("(?:{particle} ){{0,3}}{word}");
        let full_name = format!("(?:{initial}{{1,5}} ?)?(?:{word} ){{0,3}}{surname}");
        let titles = r"(?i:dhr|mevr|mw|de heer|mevrouw|meneer|mr|mrs|ms|miss|dr|drs|ir|ing|prof|herrn?|frau|madame|monsieur|mme|mlle|sra?|señora?|sig(?:ra)?|dott(?:oressa)?|pan[ie]?)";
        let introductions = r"(?i:mijn naam is|ik heet|my name is|mein name ist|je m['’]appelle|me llamo|mi chiamo|namens|t\.a\.v\.|attn\.?)";
        let start = r"(?:^|[^\p{L}\p{N}.])";
        let patterns = [
            format!(r"{start}({initial}{{2,6}}(?: ?\(\p{{Lu}}\p{{L}}+\) )?{surname})"),
            // With one initial it needs something in front of it, because "A. Laptop" at the start of a line is a list.
            format!(r"(?:[\p{{L}},;:(] |[,;:(])({initial}{surname})"),
            format!("{start}({initial}(?:{particle} ){{1,3}}{word})"),
            format!(r"{start}(\p{{Lu}}[\p{{L}}'’-]+, ?{initial}{{1,6}}(?: ?{particle}){{0,3}})"),
            format!(r"{start}{titles}\.? {{1,2}}(?:{titles}\.? ){{0,3}}({full_name})"),
            format!("{start}{introductions} {{1,2}}:? ?({full_name})"),
        ];
        patterns.iter().map(|pattern| regex(&format!("{pattern}{END}"))).collect()
    });
    // Two initials can also be the form of a company, or a country.
    static NOT_INITIALS: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(?:B\.V|N\.V|C\.V|V\.O\.F|U\.S|U\.K|V\.S|E\.U|P\.O|N\.B|P\.S|T\.A\.V|I\.V\.M|A\.U\.B|Z\.O\.Z|D\.D|A\.D|B\.C|S\.A|S\.R\.L|L\.P)(?:[^\w]|$)",
        )
    });
    let found = INTRODUCED.iter().flat_map(|pattern| find_all(pattern, text));
    found.filter(|found| !NOT_INITIALS.is_match(&text[found.clone()])).collect()
}

/// The names that were found before, to find them again without the rest of the name or without capitals.
#[derive(Clone, Debug, Default)]
pub struct People {
    /// Each part of a name, and whether it can be one without its capital.
    parts: HashMap<String, bool>,
}

impl People {
    /// Finds the names in a text, and those that were in an earlier one.
    pub fn find(&mut self, text: &str) -> Vec<Span> {
        let mut found = in_sentences(text);
        found.extend(introduced(text));
        for name in &found {
            self.learn(&text[name.clone()]);
        }
        found.extend(self.again(text));
        found
    }

    fn learn(&mut self, name: &str) {
        for part in name.split([' ', ',']) {
            let part = fold(part);
            let (length, kinds) = (part.chars().count(), kinds_of(&part));
            if length > 1 && !part.contains('.') && kinds & PARTICLE == 0 {
                let is_word = kinds & !(GIVEN | FAMILY) != 0;
                self.parts.insert(part, length > 2 && !is_word);
            }
        }
    }

    fn again(&self, text: &str) -> Vec<Span> {
        static WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"[\p{L}\p{M}\p{N}]+"));
        // Initials and "van der" can be in between, and a dot in something like jan.jansen.
        static BETWEEN: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"^(?:[ ._-]|(?i: (?:van|von|de|den|der|het|'t|ten|ter|te|la|le|du|di|el|al|bin|(?:\p{L}\.)+))+ )$")
        });
        const LONGEST_BETWEEN: usize = 40;
        const MOST_HYPHENS: usize = 2;
        if self.parts.is_empty() {
            return Vec::new();
        }
        let words: Vec<Span> = WORD.find_iter(text).map(|word| word.range()).collect();
        let mut found: Vec<(Span, bool)> = Vec::new();
        let mut following = 0;
        while following < words.len() {
            let at = following;
            following += 1;
            // "O'Connell" and "Anne-Marie" are one part of a name.
            let hyphens = words[at..].windows(2).take(MOST_HYPHENS);
            let hyphens =
                hyphens.take_while(|pair| matches!(&text[pair[0].end..pair[1].start], "-" | "'" | "’")).count();
            let known = (at..=at + hyphens).rev().find_map(|last| {
                let part = words[at].start..words[last].end;
                let folded = fold(&text[part.clone()]);
                // Also "Pieters laptop".
                let clear = self.parts.get(&folded).or_else(|| self.parts.get(folded.strip_suffix('s')?))?;
                Some((last, part, *clear))
            });
            let Some((last, part, clear)) = known else { continue };
            following = last + 1;
            let clear = clear || text[part.clone()].starts_with(char::is_uppercase);
            match found.last_mut() {
                Some((run, is_clear))
                    if part.start - run.end <= LONGEST_BETWEEN && BETWEEN.is_match(&text[run.end..part.start]) =>
                {
                    run.end = part.end;
                    *is_clear = true;
                }
                _ => found.push((part, clear)),
            }
        }
        found.into_iter().filter(|(_, clear)| *clear).map(|(run, _)| run).collect()
    }
}
