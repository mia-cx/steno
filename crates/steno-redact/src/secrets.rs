//! Finds passwords by the word in front of them, and keys by how they look.

use std::sync::LazyLock;

use regex::Regex;

use crate::text::{END, START, Span, find_all, regex};

/// What people write in front of a password. These can also end a longer word.
const PASSWORD_WORDS: &str = "wachtwoord(?:en)?|wagwoord|wachtwurd|paswoord|wachtzin|toegangs(?:code|sleutel)|pincode|inlogcode|beveiligingscode|verificatiecode|\
herstel(?:code|sleutel)|(?:api|geheime)[ _-]?sleutel|passwords?|passwd|passcode|pass[ -]?phrase|api[ _-]?(?:key|token|secret)|(?:client|app|shared)[ _-]?secret|\
(?:access|secret|private|recovery|security)[ _-]?key|(?:access|security|verification|recovery|login|unlock)[ _-]?code|(?:access|auth|bearer|refresh)[ _-]?token|\
passwort|passw(?:ö|oe)rter|kennwort|kennw(?:ö|oe)rter|zugangscode|sicherheitscode|mots? de passe|code d['’]accès|contrase(?:ñ|n)as?|parola d['’]ordine|palavra[ -]passe|\
adgangskode|kodeord|passord|lösenord|salasana|jelszó|lozinka|slaptažodis|parool|kata sandi|mật khẩu|κωδικός|пароль|парола|كلمة (?:المرور|السر)|סיסמה|密码|密碼|パスワード|비밀번호";
const SHORT_PASSWORD_WORDS: &str = "ww|wachtw|wwoord|pw|pwd|psw|pswd|pass|pin|mdp|clave|senha|hasło|heslo|geslo|parol[aeiă]|[sş]ifre|kennw|psk|otp|token|secret";

/// Finds what follows a word for password.
pub fn passwords(text: &str) -> Vec<Span> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        regex(&format!(r"(?i)((?:{PASSWORD_WORDS})\d?){END}|{START}((?:{SHORT_PASSWORD_WORDS})\d?){END}"))
    });
    // Something between quotes can have spaces in it, and quotes with a backslash.
    const VALUE: &str = r#"(?:((?:\\"[^"\n]{1,100}"|"(?:[^"\\\n]|\\.){1,100}"|"[^"\n]{1,100}")(?:[^\s<>,;:&(){}\[\]]\S*)?)|('[^'\n]{1,100}')[,;:)}\]]+(?:['"\s]|$)|('[^'\n]{1,100}'\S*)|(\S+))"#;
    // Between the word and a colon there can be a purpose, such as "for Outlook", "(temporary)" or "/user name".
    static AFTER_COLON: LazyLock<Regex> = LazyLock::new(|| {
        let purpose = r"(?:\s?[/&+]\s?[^\s:=]{1,30}| ?\([^()\n]{1,40}\)| (?:voor|van|for|of|für|von|pour|de|para|di|per|op|bij|on)(?: [^\s:=.!?]{1,30}){1,3})?";
        regex(&format!(
            r#"(?i)^(?:["'*_\\]{{0,3}}{purpose} {{0,3}}(?:[:=：]|->|=>)[>*_]{{0,2}}\s{{0,3}}{VALUE}|>([^\s<]+))"#
        ))
    });
    static LOOSE: LazyLock<Regex> = LazyLock::new(|| {
        let changed = "(?:gezet|gewijzigd|veranderd|aangepast|ingesteld|gereset|reset|changed|set|geändert)";
        regex(&format!(
            r"(?i)^\s{{1,3}}(?P<says>(?:(?:(?:is|was) (?:nu |now )?)?{changed}|is|was|wordt|luidt|ist|lautet|est|es|è)\s(?:(?:nu|now|op|naar|in|to|auf)\s)?)?{VALUE}"
        ))
    });
    let secret_behind = |word: Span| {
        let rest = &text[word.end..];
        let loose = || {
            let captures = LOOSE.captures(rest)?;
            let value = captures.iter().skip(2).flatten().last()?;
            looks_secret(captures.name("says").map_or("", |says| says.as_str()), value.as_str())
                .then_some(value.range())
        };
        let value = find_all(&AFTER_COLON, rest).next().or_else(loose)?;
        Some(word.end + value.start..word.end + value.end)
    };
    find_all(&WORD, text).filter_map(secret_behind).collect()
}

/// Whether something after "password" without a colon is one. "The password is expired" doesn't have one. A word with
/// only letters needs a capital, and "is" or "changed to" in front of it. Otherwise it's a name, as in "password
/// Outlook", or a place, as in "the password is in KeePass".
fn looks_secret(says: &str, value: &str) -> bool {
    static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^https?://|^[\w.+-]+@[\w-]+\.\w"));
    static WORDS: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\p{L}'’/.-]+$|^\d+(?:[-/:.]\d+)+$"));
    let core = value.trim_start_matches(['"', '\'', '(', '[']);
    let core = core.trim_end_matches(['"', '\'', ')', ']', '.', ',', ';', ':', '!', '?']);
    if core.chars().count() < 4 || LINK.is_match(core) {
        return false;
    }
    let says = says.to_lowercase();
    let says: Vec<_> = says.split_whitespace().collect();
    match says[..] {
        // In Dutch a password is changed "in" a new one.
        [.., before, "in"] if !["gewijzigd", "veranderd", "aangepast"].contains(&before) => return false,
        // This is a place, such as "is op SharePoint".
        ["is" | "was" | "ist" | "wordt", "op" | "auf"] | [_, "nu" | "now", "op" | "auf"] | [] => {}
        _ if core.chars().any(char::is_uppercase) => return true,
        _ => {}
    }
    !WORDS.is_match(core)
}

/// From this many characters, something without spaces can be a key.
const KEY_LENGTH: usize = 24;
/// The same for what's behind a prefix with an underscore, such as whsec_.
const PREFIXED_KEY_LENGTH: usize = 16;
/// The longest words that people use have about 40 letters, and those are German.
const LONGEST_WORD: usize = 40;

/// Finds keys and other long codes. In a link it looks at each part, so that the rest of the link stays.
pub fn keys(text: &str) -> Vec<Span> {
    // These say what they are, of any length.
    static KNOWN: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?:^|[^\w-])((?:sk-|[srp]k_(?:live|test)_|gh[opsur]_|github_pat_|glpat-|xox[abeprs]-|AIza|GOCSPX-|npm_|hf_|shp(?:at|ss)_|dop_v1_|SG\.)[\w.-]{10,}|A[KS]IA[A-Z\d]{16}[\w.-]*|eyJ[\w-]+\.[\w.-]+)|(-----BEGIN [A-Z ]*PRIVATE KEY-----(?s:.*?)(?:-----END [A-Z ]*PRIVATE KEY-----|$))",
        )
    });
    static PREFIXED: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?:^|[^\w-])([a-zA-Z]{2,10}_(?:[a-zA-Z]{2,10}_){0,2}[a-zA-Z\d]{16,})(?:[^\w-]|$)"));
    static PART: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"([\w~-]{{{KEY_LENGTH},}}={{0,2}})")));
    static WHOLE: LazyLock<Regex> =
        LazyLock::new(|| regex(&format!(r"(?:^|[^\w~+/.:-])([\w~+/.-]{{{KEY_LENGTH},}}={{0,2}})")));

    let prefixed = find_all(&PREFIXED, text)
        .filter(|found| text[found.clone()].rsplit('_').next().is_some_and(|key| is_key(key, PREFIXED_KEY_LENGTH)));
    let long =
        find_all(&PART, text).chain(find_all(&WHOLE, text)).filter(|found| is_key(&text[found.clone()], KEY_LENGTH));
    find_all(&KNOWN, text).chain(prefixed).chain(long).collect()
}

/// Whether a text without spaces is a key instead of a word, path or file name: letters, digits and capitals keep
/// changing. Something with only digits is a number of a person or thing.
fn is_key(text: &str, least: usize) -> bool {
    let count = text.bytes().filter(u8::is_ascii_alphanumeric).count();
    if text.len() < least || count * 3 < text.len() * 2 {
        return false;
    }
    if text.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return count > LONGEST_WORD;
    }
    let pairs = |test: fn(u8, u8) -> bool| text.as_bytes().windows(2).filter(|pair| test(pair[0], pair[1])).count();
    let digits =
        pairs(|a, b| a.is_ascii_digit() && b.is_ascii_alphabetic() || a.is_ascii_alphabetic() && b.is_ascii_digit());
    let capitals = pairs(|a, b| a.is_ascii_lowercase() && b.is_ascii_uppercase());
    digits > 0 && digits + capitals >= 3.max(count.div_ceil(6))
}
