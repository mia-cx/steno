//! Finds the numbers of people, bank accounts, cards and phones: by their format and check digit, or by the word in
//! front of them.

use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;

use crate::{
    checks::{self, Check, luhn, mod_97, values},
    countries::{Country, format},
    text::{START, Span, find_all, last_group, regex},
};

/// Finds something in a text. Making one takes a while, using it doesn't.
pub type Finder = Box<dyn Fn(&str) -> Vec<Span> + Send + Sync>;

/// Finds what all of these find.
fn all(finders: Vec<Finder>) -> Finder {
    Box::new(move |text| finders.iter().flat_map(|find| find(text)).collect())
}

/// Finds the numbers with one of these formats that pass its check.
fn formats(list: impl Iterator<Item = (&'static str, Check)>) -> Vec<Finder> {
    // Several countries can have the same format.
    let mut by_format = BTreeMap::<_, Vec<Check>>::new();
    for (text, check) in list {
        by_format.entry(text).or_default().push(check);
    }
    let finder = |(text, checks): (&str, Vec<Check>)| -> Finder {
        // A dot, comma, slash or hyphen with a digit on the other side makes it a part of a longer number.
        let pattern = regex(&format!(
            r"(?:^|[^\p{{L}}\d.,/-]|(?:^|[^\d])[.,/-])({})(?:$|[^\p{{L}}\d.,/-]|[.,/-](?:$|[^\d]))",
            format(text)
        ));
        Box::new(move |text| {
            let passes = |found: &Span| checks.iter().any(|check| check(&values(&text[found.clone()])));
            find_all(&pattern, text).filter(passes).collect()
        })
    };
    by_format.into_iter().map(finder).collect()
}

/// Finds what follows one of these words, such as the number in "passport no. X1234567", as long as `accepts` does. A
/// number like that needs no check digit or format of its own.
fn named(words: &str, value: &str, accepts: fn(&str) -> bool) -> Finder {
    let pattern = regex(&format!(
        r#"{START}(?P<word>(?i:{words})(?:[ -]?(?i:nummer|number|num(?:mer)?|nr|no|n[°º]))?)\.?(?: ?\([^()\n]{{1,30}}\))?["'*]{{0,2}}\s{{0,3}}(?:[:=#]|(?i:is|was|ist|est|es))?["'*]{{0,2}}\s{{0,3}}(?:{value})"#
    ));
    Box::new(move |text| {
        let (mut found, mut from) = (Vec::new(), 0);
        while let Some(captures) = pattern.captures_at(text, from) {
            let word = captures.name("word").expect("a match has a word");
            let value = captures.iter().flatten().last().expect("a match has a value");
            // In "cards" the word goes on, so it's another one.
            if text[word.end()..].starts_with(char::is_alphanumeric) {
                from = word.end();
                continue;
            }
            from = value.end();
            if accepts(value.as_str()) {
                found.push(value.range());
            }
        }
        found
    })
}

fn count_digits(text: &str) -> usize {
    text.bytes().filter(u8::is_ascii_digit).count()
}

/// One piece, or groups that belong together. A group in front of a colon or a small letter is the next word.
const NUMBER: &str = r"([A-Z]{0,4}\d{6,}[A-Z\d]{0,6})(?:[^\p{L}\d]|$)|([A-Z\d]{1,12}(?:[ ./-]{1,3}[A-Z\d]{1,12}){1,7})(?:[^\p{L}\d:]|$)|([A-Z\d]{1,12})(?:[^\p{L}\d]|$)";

const ID_WORDS: &str = "bsn|burgerservice|sofi|sociaal[ -]?fiscaal|rijksregister|onderwijs|social security|ssn|sin|tfn|nino|national insurance|nhs|pps|national id(?:entity)?|id[ -]?(?:card|kaart)|identiteitskaart|identiteitsbewijs|paspoort|passport|rijbewijs|driver'?s? licen[cs]e|driving licen[cs]e|\
steuer-?id|steueridentifikations|sozialversicherungs|svnr|ahv|avs|reisepass|personalausweis|ausweis|führerschein|numéro de sécurité sociale|sécurité sociale|nir|niss|insz|passeport|carte d['’]identité|permis de conduire|codice fiscale|carta d['’]identità|passaporto|patente|dni|nie|nif|\
seguridad social|pasaporte|cédula|curp|cpf|rg|passaporte|cartão de cidadão|pesel|dowód osobisty|paszport|cnp|oib|jmbg|егн|снилс|паспорт|personnummer|fødselsnummer|cpr|henkilötunnus|hetu|kennitala|isikukood|asmens kodas|personas kods|rodné číslo|taj|személyi igazolvány|útlevél|\
t\\.?c\\.? kimlik|kimlik|aadhaar|pan card|cnic|nric|nik|ktp|my number|身份证|身分證|マイナンバー|주민등록번호|תעודת זהות|emirates id|iqama";
/// For the numbers that care professionals have. "Big" is a word too, so those need a long number.
const PROFESSION_WORDS: &str = r"big(?:[ -]?reg(?:istratie|\.)?)?|agb(?:[ -]?code)?|skp|kig|riziv|inami|rpps|adeli|lanr|gmc|nmc(?: pin)?|npi|hcpc|ahpra";
const PATIENT_WORDS: &str = "(?:pati[eë]nt|cli[eë]nt|zorg|dossier|zorgdossier|behandel|polis|verzekerden|verzekerings)(?:en)?[ -]?(?:nummer|nr|no)|(?:patient|medical record|chart|insurance policy|health insurance)[ -]?(?:number|no|id)|client[ -]number|mrn|\
(?:patienten|versicherten|fall)[ -]?(?:nummer|nr)|numéro de (?:patient|dossier)|número de (?:paciente|expediente)";

/// Finds the numbers of people: those with the format and check digit of a country, and those that are called that.
pub fn ids(countries: &[Country]) -> Finder {
    let mut finders = formats(countries.iter().flat_map(|country| country.ids).copied());
    finders.push(named(ID_WORDS, NUMBER, |value| count_digits(value) >= 4));
    finders.push(named(PROFESSION_WORDS, NUMBER, |value| count_digits(value) >= 6));
    let patient_number = r"((?:[A-Z]{0,4}[-. ]?|[A-Za-z]{1,4}[-.]?)\d[\d.-]{1,14}\d)(?:[^\p{L}\d]|$)";
    finders.push(named(PATIENT_WORDS, patient_number, |_| true));
    all(finders)
}

const ACCOUNT_WORDS: &str = r"(?:bank)?rekening|bank account|account (?:number|num|nr|no)|acct\.?|sort code|routing|aba|bsb|ifsc|transit|iban|bic|swift|konto(?:nummer|nr)|bankverbindung|blz|bankleitzahl|compte bancaire|rib|cuenta(?: bancaria)?|clabe|cbu|ccc|conta(?: corrente| bancária)?|agência|conto corrente|numer konta|rachunek|bankgiro|plusgiro|tilinumero|bankoví účet|számlaszám|расч[её]тный сч[её]т|银行账号|口座番号|계좌번호";

/// Finds bank accounts: IBANs of any country, and the numbers that banks in these countries use themselves.
pub fn accounts(countries: &[Country]) -> Finder {
    let mut finders = formats(countries.iter().flat_map(|country| country.accounts).copied());
    finders.push(Box::new(ibans));
    finders.push(named(ACCOUNT_WORDS, NUMBER, |value| {
        // A BIC can have only letters.
        let is_bic =
            matches!(value.len(), 8..=11) && !value.contains(|character: char| !character.is_ascii_alphanumeric());
        count_digits(value) >= 4 || is_bic && value[..4].bytes().all(|byte| byte.is_ascii_uppercase())
    }));
    all(finders)
}

fn ibans(text: &str) -> Vec<Span> {
    static IBAN: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^A-Za-z0-9])([A-Z]{2}\d{2}(?: ?[A-Z0-9]){11,30})"));
    // With a typing error, also a digit too few or one or two too many, from countries where a code of four letters
    // for the bank says enough.
    static MISTYPED: LazyLock<Regex> = LazyLock::new(|| {
        let digits = [("NL", 10), ("GB", 14), ("IE", 14), ("LV", 13), ("BG", 14), ("GI", 15), ("RO", 16)];
        let countries = digits
            .map(|(code, digits)| format!(r"{code}\d{{2}} ?[A-Z]{{4}}(?: ?\d){{{}}}(?: \d|\d{{0,3}})", digits - 1));
        regex(&format!(r"(?:^|[^A-Za-z0-9])({})(?:[^A-Za-z0-9]|$)", countries.join("|")))
    });
    let is_iban = |text: &str| {
        let plain = values(text);
        mod_97([&plain[4..], &plain[..4]].concat()) == 1
    };
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some(captures) = IBAN.captures_at(text, from) {
        let Span { start, end } = last_group(&captures);
        // Words after an IBAN can look like a part of it, and so can the next IBAN. So this tries ever shorter ones.
        let end = (start + 15..=end).rev().find(|&end| {
            text.as_bytes()[end - 1] != b' '
                && !text[end..].starts_with(|next: char| next.is_ascii_uppercase() || next.is_ascii_digit())
                && is_iban(&text[start..end])
        });
        found.extend(end.map(|end| start..end));
        from = end.unwrap_or(start + 1);
    }
    found.extend(find_all(&MISTYPED, text));
    found
}

const CARD_WORDS: &str = "kaart|(?:bank|credit|debit)[ -]?(?:kaart|card)|card|pas(?:nummer|nr|no)|kreditkarten|karten|numéro de (?:la )?carte|carte (?:bancaire|bleue|de crédit)|número de (?:la )?tarjeta|tarjeta|carta di credito|cartão|numer karty|номер карты|卡号|カード番号|카드번호";
const SECURITY_CODE_WORDS: &str = "cvc2?|cvv2?|cid|csc|security code|card code|prüfziffer|kartenprüfnummer|beveiligingscode|cryptogramme(?: visuel)?|código de seguridad|código de segurança|codice di sicurezza";
const EXPIRY_WORDS: &str = r"exp(?:iry|ires|\.)?(?: date)?|expiration(?: date)?|valid (?:thru|until|to)|geldig (?:tot|t/m)|vervaldatum|verloopt|gültig bis|ablaufdatum|expire (?:le|fin)|date d['’]expiration|vencimiento|caducidad|validade|scadenza|ważna do";

/// Finds card numbers by their check digit and how they start, because other long numbers have a check digit too, and
/// what's said to be a card's number, security code or expiry date.
pub fn cards(countries: &[Country]) -> Finder {
    let large_networks =
        r"4(?:\d{12}|\d{15}|\d{18})|(?:5[0-8]|6\d|2[2-7]|35)\d{14}|3[47]\d{13}|3[068]\d{12}|62\d{14,17}";
    let starts = countries.iter().map(|country| country.cards).filter(|cards| !cards.is_empty());
    let starts = regex(&format!("^(?:{})$", starts.chain([large_networks]).collect::<Vec<_>>().join("|")));
    // A hash can have a card number in it.
    let pattern = regex(
        r"[\da-fA-F]{32,}|(?:^|[^\d])(\d{4} \d{4} \d{4} \d{4}(?: \d{1,3})?|\d{4}-\d{4}-\d{4}-\d{4}(?:-\d{1,3})?|\d{4} \d{6} \d{4,5}|\d{4}-\d{6}-\d{4,5}|\d{13,19})(?:[^\d]|$)",
    );
    let is_card = move |text: &str| {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        luhn(&values(&digits)) && starts.is_match(&digits)
    };
    let numbers = move |text: &str| {
        let (mut found, mut from) = (Vec::new(), 0);
        while let Some(captures) = pattern.captures_at(text, from) {
            let Some(card) = captures.get(1) else {
                from = captures.get_match().end();
                continue;
            };
            // Three digits after a number can be a part of it, or its security code.
            let shorter = card.as_str().rsplit_once([' ', '-']).map_or("", |(front, _)| front);
            let number = [card.as_str(), shorter].into_iter().find(|number| is_card(number));
            found.extend(number.map(|number| card.start()..card.start() + number.len()));
            // Another number in front of the card can look like its first digits, so the next can start inside this.
            from = card.start() + card.as_str().find([' ', '-']).unwrap_or(card.len());
        }
        found
    };
    all(vec![
        Box::new(numbers),
        named(CARD_WORDS, r"(\d[\d -]{2,22}\d)(?:[^\d]|$)", |value| count_digits(value) >= 3),
        named(SECURITY_CODE_WORDS, r"(\d{3,4})(?:[^\d]|$)", |_| true),
        named(EXPIRY_WORDS, r"((?:0[1-9]|1[0-2]) ?[/-] ?(?:20)?\d{2})(?:[^\d/-]|$)", |_| true),
    ])
}

const PHONE_WORDS: &str = r"tel(?:\.|efoon|ephone|efon|efono|éfono|éphone|efone)?|phone|mob(?:\.|iel|ile|il)?|gsm|handy|cell(?: phone)?|06|whatsapp|fax|portable|móvil|celular|cellulare|puhelin|telefonn[íý] číslo|тел(?:\.|ефон)?|电话|電話|전화";

fn starts_with_date(text: &str) -> bool {
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^\d{1,2}(?:-\d{1,2}-\d{2,4}|/\d{1,2}/\d{2,4}|\.\d{1,2}\.\d{4})(?:$|[^\d./-]|[./-](?:$|[^\d]))")
    });
    DATE.is_match(text)
}

/// Finds phone numbers: with a country code of any country, and as people in these countries dial them.
pub fn phones(countries: &[Country]) -> Finder {
    let mut finders =
        formats(countries.iter().flat_map(|country| country.phones).map(|text| (*text, checks::any as Check)));
    let international = regex(
        r"(?:^|[^\d+])((?:\+|00)31[ -]?(?:\(0\)[ -]?)?[1-9](?:[ -]?\d){8}|(?:\+|00)[1-9]\d{0,2}[ -]?(?:\(0\)[ -]?)?\d(?:[ .-]?\d){6,11}|\+[1-9]\d{0,2}[ -]?\(\d{1,4}\)(?:[ .-]?\d){5,9})(?:[^\d]|$)",
    );
    finders.push(Box::new(move |text| find_all(&international, text).collect()));
    let mut by_start = BTreeMap::new();
    for (start, least, most) in countries.iter().filter_map(|country| country.dialled) {
        let other = by_start.entry(start).or_insert((least, most));
        *other = (least.min(other.0), most.max(other.1));
    }
    finders.extend(by_start.into_iter().map(|(start, (least, most))| dialled(start, least, most)));
    finders.push(named(PHONE_WORDS, r"(\+?\(?\d[\d ().-]{4,20}\d)(?:[^\d]|$)", |value| {
        count_digits(value) >= 6 && !starts_with_date(value)
    }));
    all(finders)
}

/// Finds national phone numbers that start like this.
fn dialled(start: &str, least: usize, most: usize) -> Finder {
    let pattern = regex(&format!(
        r"(?:^|[^\p{{L}}\d+.,/-]|(?:^|[^\d])[.,/-])(\(?{start}\d{{0,12}}\)?(?:[ ./-]{{1,3}}\d{{2,8}}){{0,5}})(?:[^\p{{L}}\d]|$)"
    ));
    Box::new(move |text| {
        let (mut found, mut from) = (Vec::new(), 0);
        while let Some(captures) = pattern.captures_at(text, from) {
            let Span { start, end } = last_group(&captures);
            // Another number can follow it, also of a phone, so this tries ever fewer groups. A date can start with a
            // 0 too.
            let mut number = &text[start..end];
            while count_digits(number) > most && !starts_with_date(number) {
                let shorter = number.trim_end_matches(|last: char| last.is_ascii_digit());
                number = shorter.trim_end_matches(|last: char| !last.is_ascii_digit());
            }
            if count_digits(number) >= least && !starts_with_date(number) {
                from = start + number.len();
                found.push(start..from);
            } else {
                let digits =
                    text[start..].trim_start_matches('(').trim_start_matches(|next: char| next.is_ascii_digit());
                from = text.len() - digits.len();
            }
        }
        found
    })
}
