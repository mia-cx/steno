//! Whether a browser window is a private one, in which nothing that is typed should stay.
//!
//! No browser tells this in an attribute of its own, only in the title that it gives the window for VoiceOver. What each
//! one writes there, and where that comes from, is in `docs/research/tab.md`.

/// How the private windows of a browser can be told from the others.
enum Browser {
    /// Its private windows have one of [`WORDS`] in the title.
    Words,
    /// Made from Chromium. Every title has the name of the browser, and a private one has a word in brackets after it. Without
    /// the name it is the title of something else, such as a dialog of the page, and nobody knows what is behind that.
    Chromium { name: &'static str, words: &'static [&'static str] },
    /// It has private windows, and nobody knows how they look.
    Unknown,
}

fn browser(app: &str) -> Option<Browser> {
    let chromium = |name| Browser::Chromium { name, words: INCOGNITO };
    Some(match app {
        "com.apple.Safari" | "com.apple.SafariTechnologyPreview" => Browser::Words,
        "org.mozilla.firefox" | "org.mozilla.firefoxdeveloperedition" | "org.mozilla.nightly" => Browser::Words,
        "app.zen-browser.zen" => Browser::Words,
        "com.google.Chrome" | "com.google.Chrome.beta" | "com.google.Chrome.dev" | "com.google.Chrome.canary" => {
            chromium("google chrome")
        }
        "org.chromium.Chromium" => chromium("chromium"),
        "net.imput.helium" => chromium("helium"),
        "com.microsoft.edgemac"
        | "com.microsoft.edgemac.Beta"
        | "com.microsoft.edgemac.Dev"
        | "com.microsoft.edgemac.Canary" => Browser::Chromium { name: "microsoft edge", words: EDGE },
        "com.brave.Browser" | "com.brave.Browser.beta" | "com.brave.Browser.nightly" => {
            Browser::Chromium { name: "brave", words: BRAVE }
        }
        "com.vivaldi.Vivaldi" | "company.thebrowser.Browser" => Browser::Unknown,
        _ => return None,
    })
}

/// Whether the window with this title is a private one of this app. In a browser that has them, it is one as long as nothing
/// says otherwise. A page can write words in the title, but it can't take away what the browser adds.
pub fn is_private(app: &str, title: Option<&str>) -> bool {
    let Some(browser) = browser(app) else { return false };
    let Some(title) = title.map(plain).filter(|title| !title.is_empty()) else { return true };
    match browser {
        Browser::Unknown => true,
        Browser::Words => WORDS.iter().any(|word| title.contains(word)),
        Browser::Chromium { name, words } => {
            let Some((_, rest)) = title.rsplit_once(name) else { return true };
            // The name of a profile comes after a dash or a colon, and can have brackets too.
            let next = rest.split(['-', '‑', '–', '—', ':', ',']).next().unwrap_or_default();
            // A small window on top has the title of the page alone, so there the page can write the name as well.
            let last = title.strip_suffix([')', '）']).and_then(|title| title.rsplit(['(', '（']).next());
            next.contains(['(', '（']) || last.is_some_and(|last| words.contains(&last))
        }
    }
}

/// Small letters and plain spaces, without the marks that nobody sees.
fn plain(title: &str) -> String {
    let is_mark =
        |c: char| matches!(c, '\u{200B}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let title: String = title.chars().filter(|c| !is_mark(*c)).collect();
    title.replace('\u{A0}', " ").trim().to_lowercase()
}

/// What Safari, Firefox and Zen call it, in every language that they have.
#[rustfmt::skip]
const WORDS: &[&str] = &[
    "anonymné prezeranie", "anonymní procházení", "anonymní prohlížení", "brabhsadh prìobhaideach",
    "duyệt riêng tư", "duyệt web riêng tư", "gizli gezinti", "huliðsvafur", "ichinan okem pa k'amaya'l",
    "kundaha ñemi", "meramban privat", "merdeiñ prevez", "modus privat", "məxfi səyahət", "nabigatze pribatua",
    "navegacion privada", "navegació privada", "navegación privada", "navegaçion privâ", "navegação privada",
    "navegação privativa", "navigare privată", "navigation private", "navigation privée", "navigatzione privada",
    "navigazion privade", "navigazione anonima", "navigazione privata", "pelayaran peribadi", "penelusuran pribadi",
    "penjelajahan pribadi", "pori preifat", "privaatne veebilehitsemine", "privat browser", "privat browsing",
    "privat nettlesing", "privat surfning", "privata retumo", "private browsing", "privater modus",
    "privates surfen", "privatno pregledanje", "privatno pregledavanje", "privatno pretraživanje",
    "priveenavigaasje", "privát böngészés", "privémodus", "privénavigatie", "privātā pārlūkošana", "priwatny modus",
    "przeglądanie prywatne", "shfletim privat", "súkromné prehliadanie", "tryb prywatny", "tunigin tusligt",
    "yksityinen selaus", "zasebno brskanje", "özel dolaşma", "ιδιωτική περιήγηση", "жекелік шолу",
    "поверително сърфиране", "приватний перегляд", "приватно прегледање", "приватный просмотр",
    "прыватнае агляданне", "тамошобинии махфӣ", "тамошобинии хусусӣ", "частный доступ", "գաղտնի դիտարկում",
    "גלישה פרטית", "التصفح الخاص", "مرور ناشناس", "نجی براؤزنگ", "گشتن سیخومی", "गोपनीय ब्राउज़िंग",
    "ব্যক্তিগত ব্রাউজিং", "ਪ੍ਰਾਈਵੇਟ ਬਰਾਊਜ਼ਿੰਗ", "అంతరంగిక విహరణ", "ఆంతరంగిక విహారణ", "സ്വകാര്യ തിരച്ചിൽ",
    "පෞද්. පිරික්සුම", "පෞද්ගලික පිරික්සුම", "การเรียกดูแบบส่วนตัว", "ท่องเว็บแบบส่วนตัว", "ການທ່ອງເວັບແບບສ່ວນຕົວ",
    "პირადი თვალიერება", "ᱯᱨᱟᱭᱣᱮᱴ ᱵᱽᱨᱟᱣᱩᱡᱤᱝ", "プライベートブラウジング", "プライベートブラウズ", "无痕浏览", "私密瀏覽", "隐私浏览", "隱私瀏覽模式",
    "개인정보 보호 브라우징", "사생활 보호 모드",
];

/// What Edge calls it, in every language that it has.
const EDGE: &[&str] = &["inprivate", "„inprivate“", "v režime inprivate"];

/// What Chromium calls it, in every language that it has.
#[rustfmt::skip]
const INCOGNITO: &[&str] = &[
    "anhysbys", "anonimni način", "anonimno", "anonym", "anonymní režim", "bez arhiviranja", "e fshehtë",
    "ezkutuko moduan", "gizli mod", "hali fiche", "huliðsgluggi", "i-incognito", "in incognito", "incognito",
    "incògnit", "incógnito", "inkognito", "inkognito režīms", "inkognitó mód", "inkoqnito", "modo anônimo",
    "navegação anónima", "navigation privée", "samaran", "ανώνυμη περιήγηση", "анонімний перегляд",
    "без архивирања", "жашыруун", "инкогнито", "нууцлал", "інкогніта", "ինկոգնիտո", "גלישה בסתר", "التصفح المتخفي",
    "ناشناس", "پوشیدگی", "गुप्त", "ইনক’গনিট’", "ছদ্মবেশী", "ਗੁਮਨਾਮ", "છૂપી", "ଇନ୍‌କଗ୍ନିଟୋ", "மறைநிலை", "అజ్ఞాతంగా",
    "ಅದೃಶ್ಯ", "ആള്‍മാറാട്ടം", "โหมดไม่ระบุตัวตน", "ບໍ່ເປີດເຜີຍຕົນຕົວ", "ရုပ်ဖျက်", "ინკოგნიტო", "ማንነትን የማያሳውቅ",
    "អនាមិក", "ẩn danh", "シークレット モード", "无痕", "無痕模式", "시크릿 모드",
];

/// What Brave calls it instead.
#[rustfmt::skip]
const BRAVE: &[&str] = &[
    "anhysbys", "brez beleženja zgodovine", "ezkutua", "faragha", "gizli", "huliðsgluggi", "i-incognito",
    "incognito", "incógnito", "inkognito", "inkognito režīms", "kişisel", "maxfiy", "navegação privada",
    "navigation privée", "pribadi", "pribado", "privaatne", "privado", "privat", "private", "privatno", "privato",
    "privát", "privé", "prywatny", "riêng tư", "soukomé", "sulit", "súkromný", "yksityinen", "ιδιωτικό",
    "без архивирања", "жашыруун", "жеке", "нууцлалтай", "поверителен", "приватне", "приватно", "приватное",
    "інкогніта", "ինկոգնիտո", "גלישה בסתר", "خاص", "خصوصی", "پوشیدگی", "गुप्त", "निजी", "प्राइवेट", "ইনক’গনিট’",
    "ਪ੍ਰਾਈਵੇਟ", "ખાનગી", "ଇନ୍‌କଗ୍ନିଟୋ", "மறைநிலை", "అజ్ఞాతంగా", "ಖಾಸಗಿ", "ആള്‍മാറാട്ടം", "පෞද්ගලික", "ส่วนตัว",
    "პირადი", "የግል", "ឯកជន", "プライベート", "无痕", "無痕模式", "시크릿",
];

#[cfg(test)]
mod tests {
    use super::*;

    const SAFARI: &str = "com.apple.Safari";
    const FIREFOX: &str = "org.mozilla.firefox";
    const CHROME: &str = "com.google.Chrome";
    const BRAVE: &str = "com.brave.Browser";
    const EDGE: &str = "com.microsoft.edgemac";
    const HELIUM: &str = "net.imput.helium";

    #[test]
    fn a_private_window_of_every_browser_is_known() {
        for (app, title) in [
            (SAFARI, "Tulips, Private Browsing"),
            (SAFARI, "Tulips, „Privates Surfen“"),
            (SAFARI, "\u{200F}Tulips، التصفح الخاص"),
            (SAFARI, "ท่องเว็บแบบส่วนตัวเรื่องTulips"),
            (FIREFOX, "Tulips — Private Browsing"),
            (FIREFOX, "Mozilla Firefox — Navigation privée de Mozilla Firefox"),
            (FIREFOX, "Tulips — Mia — Privénavigatie"),
            ("app.zen-browser.zen", "Zen Browser — プライベートブラウジング"),
            (CHROME, "Tulips - Google Chrome (Incognito)"),
            ("com.google.Chrome.canary", "Tulips - Google Chrome Canary 版（无痕）"),
            (CHROME, "„Tulips“ – „Google Chrome“ (Inkognito)"),
            (EDGE, "Tulips - Microsoft\u{200B} Edge (InPrivate)"),
            (HELIUM, "Tulips - Helium (Incógnito)"),
            (BRAVE, "Tulips - Brave (Navigation privée)"),
            // Words that no list has.
            (BRAVE, "Tulips - Brave (something new)"),
        ] {
            assert!(is_private(app, Some(title)), "{app}: {title}");
        }
    }

    #[test]
    fn an_ordinary_window_is_none() {
        for (app, title) in [
            (SAFARI, "Tulips"),
            (FIREFOX, "Tulips — Mia"),
            (FIREFOX, "Mozilla Firefox"),
            (CHROME, "Tulips - Google Chrome"),
            (CHROME, "Tulips (1) - Google Chrome - Mia (Work)"),
            (CHROME, "Is this (Incognito)? - Google Chrome"),
            (CHROME, "Tulips\u{A0}– Google\u{A0}Chrome: Mia"),
            (EDGE, "Tulips - Microsoft\u{200B} Edge"),
            (HELIUM, "Tulips - Helium – Mia"),
            (BRAVE, "Tulips - Brave"),
            ("com.apple.Notes", "How Private Browsing works"),
        ] {
            assert!(!is_private(app, Some(title)), "{app}: {title}");
        }
        assert!(!is_private("com.apple.Notes", None));
    }

    /// Every one of these is a title that a private window can have too.
    #[test]
    fn a_browser_window_that_doesnt_say_it_is_ordinary_counts_as_private() {
        for app in [SAFARI, FIREFOX, CHROME, EDGE, HELIUM, BRAVE] {
            assert!(is_private(app, None) && is_private(app, Some(" \u{200E}")), "{app}");
        }
        for (app, title) in [
            // The page asks something, and the window has the title of that question.
            (CHROME, "example.com says"),
            // A small window on top, where everything before the brackets is from the page.
            (CHROME, "Tulips - Google Chrome - Mia (Incognito)"),
            (BRAVE, "Tulips - Brave - Mia (Privat)"),
            ("com.vivaldi.Vivaldi", "Tulips - Vivaldi"),
            ("company.thebrowser.Browser", "Tulips"),
        ] {
            assert!(is_private(app, Some(title)), "{app}: {title}");
        }
    }

    /// The titles are compared in this form.
    #[test]
    fn every_word_can_be_found() {
        for word in [WORDS, INCOGNITO, super::BRAVE, super::EDGE].concat() {
            assert_eq!(plain(word), word);
        }
    }
}
