//! What numbers and addresses look like per country.

use crate::checks::*;

/// A country whose numbers, dates and addresses can be hidden.
#[derive(Debug, Clone, Copy)]
pub struct Country {
    /// Its ISO code, such as `NL`.
    pub code: &'static str,
    /// For the names of months and streets.
    pub(crate) languages: &'static [&'static str],
    /// Numbers of people, each a [`format`] with its check.
    pub(crate) ids: &'static [(&'static str, Check)],
    /// Numbers of bank accounts, as banks in the country write them.
    pub(crate) accounts: &'static [(&'static str, Check)],
    /// How a national phone number starts, with the fewest and the most digits it has.
    pub(crate) dialled: Option<(&'static str, usize, usize)>,
    /// Formats of phone numbers that don't start with a 0.
    pub(crate) phones: &'static [&'static str],
    /// Cards that only this country has, by how their numbers start.
    pub(crate) cards: &'static str,
    /// Most postcodes are plain numbers, so this format only counts behind a street.
    pub(crate) postcode: &'static str,
    /// A pattern for postcodes that nothing else looks like, so these count by themselves.
    pub(crate) clear_postcode: &'static str,
    /// A postcode with the code of the country, which only counts in front of the name of a town.
    pub(crate) coded_postcode: &'static str,
    /// Postcodes that only count behind the name of a town, because "OK 12345" can be anything.
    pub(crate) town_postcode: &'static str,
    /// Whether people write the month before the day.
    pub(crate) month_first: bool,
}

impl Country {
    /// Every country Steno knows.
    pub const ALL: &'static [Country] = COUNTRIES;

    /// The country with this ISO code, if Steno knows it.
    pub fn from_code(code: &str) -> Option<Country> {
        COUNTRIES.iter().find(|country| country.code == code).copied()
    }
}

/// Turns a format into a pattern: `#` is a digit, `A` a capital, `X` either, a space a separator and `_` one that can
/// be left out. Anything between `<` and `>` is a pattern already.
pub fn format(text: &str) -> String {
    let (mut pattern, mut ready) = (String::new(), false);
    for character in text.chars() {
        match character {
            '<' | '>' => ready = character == '<',
            _ if ready => pattern.push(character),
            '#' => pattern += r"\d",
            'A' => pattern += "[A-Z]",
            'X' => pattern += r"[A-Z\d]",
            ' ' => pattern += "[ ./-]",
            '_' => pattern += "[ ./-]?",
            _ => pattern += &regex::escape(character.encode_utf8(&mut [0; 4])),
        }
    }
    pattern
}

/// National numbers that start with a 0, with this many digits.
const fn from_0(least: usize, most: usize) -> Option<(&'static str, usize, usize)> {
    Some(("0[1-9]", least, most))
}
const NORTH_AMERICAN: &[&str] = &[r"<\(?[2-9]\d{2}\)?[ .-]{1,2}[2-9]\d{2}[ .-]\d{4}>"];
const NONE: Country = Country {
    code: "",
    languages: &[],
    ids: &[],
    accounts: &[],
    dialled: None,
    phones: &[],
    cards: "",
    postcode: "",
    clear_postcode: "",
    coded_postcode: "",
    town_postcode: "",
    month_first: false,
};

/// Without a good check digit, a format has its separators, because plain digits can be anything.
#[rustfmt::skip]
const COUNTRIES: &[Country] = &[
    Country { code: "NL", languages: &["nl"], ids: &[("#########", nl_person), ("#### ## ###", nl_person), ("### ### ###", nl_person), (r"<[0-9]9\d{9}>", any)], dialled: from_0(10, 10), accounts: &[("##.##.##.###", nl_account)], postcode: r"<[1-9]\d{3} ?[A-Z]{2}>", ..NONE },
    Country { code: "BE", languages: &["nl", "fr", "de"], ids: &[("##_##_##_###_##", be_person)], dialled: from_0(9, 10), accounts: &[("###-#######-##", be_account)], cards: r"6703\d{13}", postcode: "####", coded_postcode: r"B-\d{4}", ..NONE },
    Country { code: "LU", languages: &["fr", "de", "lb"], ids: &[(r"<(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{5}>", any)], postcode: "####", coded_postcode: r"L-\d{4}", ..NONE },
    Country { code: "DE", languages: &["de"], ids: &[("##_###_###_###", de_tax), ("##_######_A_###", de_pension)], dialled: from_0(7, 12), postcode: "#####", coded_postcode: r"D-\d{5}", ..NONE },
    Country { code: "AT", languages: &["de"], ids: &[("####_######", at_person)], dialled: from_0(7, 13), postcode: "####", coded_postcode: r"A-\d{4}", ..NONE },
    Country { code: "CH", languages: &["de", "fr", "it"], ids: &[("756_####_####_##", ean)], dialled: from_0(10, 10), accounts: &[(r"##-<\d{2,6}>-#", any)], postcode: "####", coded_postcode: r"CH-\d{4}", ..NONE },
    Country { code: "FR", languages: &["fr"], ids: &[("#_##_##_#X_###_###_##", fr_person), ("#############", fr_tax)], dialled: from_0(10, 10), accounts: &[("##### ##### XXXXXXXXXXX ##", any)], postcode: "#####", ..NONE },
    Country { code: "GB", languages: &["en"], ids: &[("AA_##_##_##_<[A-D]>", gb_insurance), ("### ### ####", gb_health)], dialled: from_0(10, 11), accounts: &[("##-##-##<[ ,/]{1,3}>########", any)], clear_postcode: r"(?:GIR 0AA|[A-PR-UWYZ][A-HK-Y]?\d[\dA-HJKPSTUW]? \d(?:[ABD-FHJLNP-SUW-Z][ABD-HJLNP-UW-Z]|[GT][AD-HJLNP-UW-Z]))", ..NONE },
    Country { code: "IE", languages: &["en"], ids: &[("#######<[A-W][A-IW]?>", ie_person)], dialled: from_0(8, 10), clear_postcode: r"(?:[AC-FHKNPRTV-Y]\d{2}|D6W) (?:[AC-FHKNPRTV-Y][\dAC-FHKNPRTV-Y]{3}|\d[AC-FHKNPRTV-Y][\dAC-FHKNPRTV-Y]{2}|\d{2}[AC-FHKNPRTV-Y][\dAC-FHKNPRTV-Y]|\d{3}[AC-FHKNPRTV-Y])", ..NONE },
    Country { code: "ES", languages: &["es", "ca"], ids: &[("########_A", es_person), ("<[XYZ]>_#######_A", es_foreigner)], phones: &[r"<[6789]\d{2}> ### ###", r"<[6789]\d{2}> ## ## ##", r"<[6789]\d> ### ## ##"], accounts: &[("#### #### ## ##########", any)], postcode: "#####", ..NONE },
    Country { code: "PT", languages: &["pt"], ids: &[("###_###_###", pt_person)], phones: &[r"<[29]\d{2}> ### ###", r"<[29]\d> ### ## ##"], postcode: "####-###", ..NONE },
    Country { code: "IT", languages: &["it"], ids: &[(r"<[A-Z]{6}[\dLMNP-V]{2}[A-EHLMPRST][\dLMNP-V]{2}[A-Z][\dLMNP-V]{3}[A-Z]>", it_person)], dialled: from_0(8, 11), phones: &[r"<3\d{2}>_### <\d{3,4}>", r"<3\d{2}> ##_##_###"], postcode: "#####", ..NONE },
    Country { code: "DK", languages: &["da"], ids: &[("######_####", dk_person)], phones: &["## ## ## ##"], accounts: &[("#### ##########", any)], cards: r"5019\d{12}", postcode: "####", ..NONE },
    Country { code: "NO", languages: &["nb"], ids: &[("######_#####", no_person)], phones: &["## ## ## ##", "### ## ###"], accounts: &[("####_##_#####", no_account)], postcode: "####", ..NONE },
    Country { code: "SE", languages: &["sv"], ids: &[(r"<(?:19|20)?\d{6}[-+]?\d{4}>", se_person)], dialled: from_0(8, 10), postcode: "###_##", month_first: true, ..NONE },
    Country { code: "FI", languages: &["fi", "sv"], ids: &[(r"<\d{6}[-+A-FU-Y]\d{3}[\dA-Z]>", fi_person)], dialled: from_0(8, 11), postcode: "#####", ..NONE },
    Country { code: "IS", languages: &["is"], ids: &[("######_####", is_person)], phones: &["### ####"], accounts: &[("####-##-######", any)], postcode: "###", ..NONE },
    Country { code: "EE", languages: &["et"], ids: &[("###########", baltic_person)], phones: &[r"<5\d{2,3}> ####", r"<[3-9]\d{2}> ####"], postcode: "#####", ..NONE },
    Country { code: "LV", languages: &["lv"], ids: &[("######-#####", lv_person)], phones: &["## ### ###"], postcode: "LV-####", clear_postcode: r"LV-\d{4}", ..NONE },
    Country { code: "LT", languages: &["lt"], ids: &[("###########", baltic_person)], dialled: Some(("[08]", 9, 9)), postcode: "<(?:LT-)?>#####", clear_postcode: r"LT-\d{5}", month_first: true, ..NONE },
    Country { code: "PL", languages: &["pl"], ids: &[("###########", pl_person)], phones: &["### ### ###", "## ### ## ##"], accounts: &[("##_####_####_####_####_####_####", pl_account)], postcode: "##-###", ..NONE },
    Country { code: "CZ", languages: &["cs"], ids: &[("######_####", cz_person), (r"<\d{6}/\d{3}>", cz_person)], phones: &[r"<[2-7]\d{2}> ### ###"], accounts: &[(r"<(?:\d{1,6}-)?\d{6,10}/\d{4}>", any)], postcode: "###_##", ..NONE },
    Country { code: "SK", languages: &["sk"], ids: &[("######_####", cz_person), (r"<\d{6}/\d{3}>", cz_person)], dialled: from_0(10, 10), accounts: &[(r"<(?:\d{1,6}-)?\d{6,10}/\d{4}>", any)], postcode: "###_##", ..NONE },
    Country { code: "HU", languages: &["hu"], ids: &[("### ### ###", hu_person)], dialled: Some(("06", 10, 11)), accounts: &[(r"########-########<(?:-\d{8})?>", any)], postcode: "####", month_first: true, ..NONE },
    Country { code: "RO", languages: &["ro"], ids: &[("#############", ro_person)], dialled: from_0(10, 10), postcode: "######", ..NONE },
    Country { code: "BG", languages: &["bg"], ids: &[("##########", bg_person)], dialled: from_0(8, 10), postcode: "####", ..NONE },
    Country { code: "MD", languages: &["ro", "ru"], dialled: from_0(9, 9), postcode: "MD-####", clear_postcode: r"MD-\d{4}", ..NONE },
    Country { code: "HR", languages: &["hr"], ids: &[("###########", iso_11_10)], dialled: from_0(9, 10), postcode: "#####", ..NONE },
    Country { code: "SI", languages: &["sl"], ids: &[("#############", yugoslav_person)], dialled: from_0(9, 9), postcode: "####", ..NONE },
    Country { code: "RS", languages: &["sr-Latn", "sr"], ids: &[("#############", yugoslav_person)], dialled: from_0(9, 10), accounts: &[("###-#############-##", any)], postcode: "#####", ..NONE },
    Country { code: "BA", languages: &["bs", "hr", "sr"], ids: &[("#############", yugoslav_person)], dialled: from_0(9, 9), postcode: "#####", ..NONE },
    Country { code: "ME", languages: &["sr-Latn", "sr"], ids: &[("#############", yugoslav_person)], dialled: from_0(9, 9), postcode: "#####", ..NONE },
    Country { code: "MK", languages: &["mk"], ids: &[("#############", yugoslav_person)], dialled: from_0(9, 9), postcode: "####", ..NONE },
    Country { code: "AL", languages: &["sq"], ids: &[(r"<[A-T]\d[0156]\d[0-3]\d{4}[A-W]>", any)], dialled: from_0(9, 10), postcode: "####", ..NONE },
    Country { code: "GR", languages: &["el"], ids: &[("###########", gr_person)], phones: &[r"<2\d{2}> ### ####", r"<69\d> ### ####", r"<2\d{3}> ######"], postcode: "###_##", ..NONE },
    Country { code: "CY", languages: &["el", "tr", "en"], phones: &[r"<[29]\d> ######"], postcode: "####", ..NONE },
    Country { code: "MT", languages: &["mt", "en"], ids: &[("#######<[MGAPLHBZ]>", any)], phones: &[r"<[2379]\d{3}> ####"], postcode: "AAA_####", ..NONE },
    Country { code: "TR", languages: &["tr"], ids: &[("###########", tr_person)], dialled: from_0(11, 11), cards: r"9792\d{12}", postcode: "#####", ..NONE },
    Country { code: "UA", languages: &["uk", "ru"], ids: &[("##########", ua_person)], dialled: from_0(10, 10), postcode: "#####", ..NONE },
    Country { code: "RU", languages: &["ru"], ids: &[("############", ru_person), ("###-###-### ##", any)], dialled: Some(("8", 11, 11)), cards: r"220[0-4]\d{12,15}", postcode: "######", ..NONE },
    Country { code: "KZ", languages: &["kk", "ru"], ids: &[(r"<\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])[0-6]\d{5}>", any)], dialled: Some(("8", 11, 11)), postcode: "######", ..NONE },
    Country { code: "US", languages: &["en", "es"], ids: &[("###-##-####", any)], phones: NORTH_AMERICAN, postcode: r"#####<(?:-\d{4})?>", town_postcode: r"(?:(?:A[KLRZ]|C[AOT]|D[CE]|FL|GA|HI|I[ALN]|K[SY]|LA|M[ADEINOST]|N[CDEHJMVY]|O[HR]|PA|RI|S[CD]|T[NX]|UT|V[AT]|W[AIVY]) \d{5}(?:-\d{4})?|(?:ID|OK) \d{5}-\d{4})", month_first: true, ..NONE },
    Country { code: "CA", languages: &["en", "fr"], ids: &[("###_###_###", ca_person)], phones: NORTH_AMERICAN, accounts: &[(r"#####-###-<\d{7,12}>", any)], clear_postcode: r"[ABCEGHJ-NPRSTVXY]\d[ABCEGHJ-NPRSTV-Z] ?\d[ABCEGHJ-NPRSTV-Z]\d", month_first: true, ..NONE },
    Country { code: "MX", languages: &["es"], ids: &[(r"<[A-Z]{4}\d{6}[HM][A-Z]{5}[A-Z\d]\d>", mx_person), ("AAAA_######_XXX", mx_tax)], phones: &["## #### ####", "### ### ####"], accounts: &[("##################", mx_account)], postcode: "#####", ..NONE },
    Country { code: "BR", languages: &["pt"], ids: &[("###_###_###_##", br_person)], phones: &[r"<\(?\d{2}\)? ?9?\d{4}[- ]\d{4}>"], accounts: &[("####-X<[ /]{1,3}>#####-X", any)], cards: r"(?:4011|4312|4389|4514|4576|5041|5067|5090|6277|6362|6363|6500|6504|6505|6507|6509|6516|6550|6062|3841)\d{12}", postcode: "#####-###", clear_postcode: r"CEP:? ?\d{5}-?\d{3}", ..NONE },
    Country { code: "AR", languages: &["es"], ids: &[("##_########_#", ar_person), ("##.###.###", any)], dialled: from_0(10, 11), phones: &["## #### ####"], accounts: &[("######################", ar_account)], postcode: r"<A?\d{4}(?:[A-Z]{3})?>", ..NONE },
    Country { code: "CL", languages: &["es"], ids: &[(r"<\d{1,2}>_###_###-<[\dkK]>", cl_person)], phones: &["<[29]> #### ####", r"<9\d{4}> ####"], postcode: "#######", ..NONE },
    Country { code: "CO", languages: &["es"], ids: &[(r"<\d{1,3}>.###.###-#", co_person), (r"<\d{1,2}(?:\.\d{3}){2,3}>", any)], phones: &[r"<3\d{2}> ### ####"], postcode: "######", ..NONE },
    Country { code: "PE", languages: &["es"], ids: &[("########-X", pe_person)], phones: &[r"<9\d{2}> ### ###"], postcode: "#####", ..NONE },
    Country { code: "EC", languages: &["es"], ids: &[("#########_#", ec_person)], dialled: from_0(9, 10), postcode: "######", ..NONE },
    Country { code: "UY", languages: &["es"], ids: &[("#.###.###-#", uy_person)], dialled: from_0(9, 9), phones: &["#### ####"], postcode: "#####", ..NONE },
    Country { code: "VE", languages: &["es"], ids: &[(r"<[VE]>-<\d{1,2}\.?\d{3}\.?\d{3}>", any)], dialled: from_0(11, 11), postcode: "####", ..NONE },
    Country { code: "GT", languages: &["es"], ids: &[("####_#####_####", gt_person)], phones: &["#### ####"], postcode: "#####", ..NONE },
    Country { code: "DO", languages: &["es"], ids: &[("###-#######-#", luhn)], phones: NORTH_AMERICAN, postcode: "#####", ..NONE },
    Country { code: "AU", languages: &["en"], ids: &[("###_###_###", au_person)], dialled: from_0(10, 10), accounts: &[(r"###-###<[ ,/]{1,3}\d{6,10}>", any)], clear_postcode: r"(?:NSW|VIC|QLD|TAS|ACT) \d{4}", town_postcode: r"(?:SA|WA|NT) \d{4}", ..NONE },
    Country { code: "NZ", languages: &["en"], ids: &[(r"<\d{2,3}>-###-###", nz_person)], dialled: from_0(9, 11), accounts: &[(r"##-####-#######-<\d{2,3}>", any)], postcode: "####", ..NONE },
    Country { code: "JP", languages: &["ja"], ids: &[("####_####_####", jp_person)], dialled: from_0(10, 11), postcode: "###-####", clear_postcode: r"〒 ?\d{3}-?\d{4}", month_first: true, ..NONE },
    Country { code: "CN", languages: &["zh"], ids: &[(r"<\d{17}[\dXx]>", cn_person)], phones: &[r"<1[3-9]\d>_####_####"], cards: r"62\d{14,17}", postcode: "######", month_first: true, ..NONE },
    Country { code: "HK", languages: &["zh-Hant", "en"], ids: &[(r"<[A-Z]{1,2}\d{6} ?\(?[\dA]\)?>", hk_person)], phones: &[r"<[235-9]\d{3}> ####"], ..NONE },
    Country { code: "TW", languages: &["zh-Hant"], ids: &[(r"<[A-Z][1289A-D]\d{8}>", tw_person)], dialled: from_0(9, 10), postcode: r"<\d{3}(?:\d{2,3})?>", month_first: true, ..NONE },
    Country { code: "KR", languages: &["ko"], ids: &[(r"<\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])-[1-8]\d{6}>", any), ("######_#######", kr_person)], dialled: from_0(9, 11), cards: r"9\d{15}", postcode: "#####", month_first: true, ..NONE },
    Country { code: "SG", languages: &["en", "zh", "ms"], ids: &[(r"<[STFGM]\d{7}[A-Z]>", any)], phones: &[r"<[3689]\d{3}> ####"], postcode: "######", ..NONE },
    Country { code: "MY", languages: &["ms", "en"], ids: &[("######_##_####", my_person)], dialled: from_0(9, 11), postcode: "#####", ..NONE },
    Country { code: "ID", languages: &["id"], ids: &[("################", id_person)], dialled: from_0(9, 13), postcode: "#####", ..NONE },
    Country { code: "TH", languages: &["th"], ids: &[("#_####_#####_##_#", th_person)], dialled: from_0(9, 10), postcode: "#####", ..NONE },
    Country { code: "VN", languages: &["vi"], dialled: from_0(10, 11), postcode: r"<\d{5,6}>", ..NONE },
    Country { code: "PH", languages: &["fil", "en"], ids: &[("####-#######-#", any)], dialled: from_0(10, 11), postcode: "####", month_first: true, ..NONE },
    Country { code: "IN", languages: &["en", "hi"], ids: &[("####_####_####", in_person), (r"<[A-Z]{3}[ABCFGHJLPT][A-Z]\d{4}[A-Z]>", any)], dialled: from_0(11, 11), phones: &[r"<[6-9]\d{4}>_#####"], accounts: &[(r"<[A-Z]{4}0[A-Z\d]{6}>", any)], cards: r"(?:60|65|81|82)\d{14}|508\d{13}", postcode: "###_###", clear_postcode: r"(?i:pin(?: ?code)?)[ :-]{1,3}\d{3} ?\d{3}", ..NONE },
    Country { code: "PK", languages: &["en", "ur"], ids: &[("#####-#######-#", any)], dialled: from_0(10, 11), postcode: "#####", ..NONE },
    Country { code: "LK", languages: &["en", "si"], ids: &[("#########<[VX]>", any)], dialled: from_0(10, 10), postcode: "#####", month_first: true, ..NONE },
    Country { code: "IL", languages: &["he"], ids: &[("#########", luhn)], dialled: from_0(9, 10), postcode: r"<\d{5}(?:\d{2})?>", ..NONE },
    Country { code: "AE", languages: &["ar", "en"], ids: &[("784_####_#######_#", any)], dialled: from_0(9, 10), ..NONE },
    Country { code: "SA", languages: &["ar"], ids: &[(r"<[12]\d{9}>", luhn)], dialled: from_0(9, 10), postcode: "#####", ..NONE },
    Country { code: "EG", languages: &["ar"], ids: &[(r"<[23]\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{7}>", any)], dialled: from_0(10, 11), postcode: "#####", ..NONE },
    Country { code: "MA", languages: &["ar", "fr"], dialled: from_0(10, 10), postcode: "#####", ..NONE },
    Country { code: "ZA", languages: &["en", "af"], ids: &[("######_####_###", za_person)], dialled: from_0(10, 10), postcode: "####", month_first: true, ..NONE },
    Country { code: "NG", languages: &["en"], dialled: from_0(10, 11), cards: r"(?:506[01]|6500)\d{12,15}", postcode: "######", ..NONE },
    Country { code: "KE", languages: &["en", "sw"], dialled: from_0(10, 10), postcode: "#####", ..NONE },
    Country { code: "GH", languages: &["en"], ids: &[("GHA-#########-#", any)], dialled: from_0(10, 10), postcode: r"AA-<\d{3,4}>-####", clear_postcode: r"G[A-Z]-\d{3,4}-\d{4}", ..NONE },
    Country { code: "MU", languages: &["en", "fr"], ids: &[("A############X", mu_person)], phones: &[r"<5\d{3}> ####", r"<[2-8]\d{2}> ####"], postcode: "#####", ..NONE },
];
