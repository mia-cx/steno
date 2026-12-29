//! What each kind finds and what it leaves alone, with the examples from topdesk-mcp.

mod common;

use common::hidden;
use steno_redact::Kind;

#[rustfmt::skip]
const FOUND: &[(Kind, &str, &str)] = &[
    (Kind::Id, "BSN 123456782, 1234.56.782 of 123 456 782.", "BSN […], […] of […]."),
    (Kind::Date, "Geboren 3 mei 1980, op 22-12-2026 om 10:30 en 2026-12-22", "Geboren […], op […] om 10:30 en […]"),
    (Kind::Date, "May 3, 1980 or 3/5/80", "[…] or […]"),
    (Kind::Email, "Mail jan.de-vries@example.co.uk, graag.", "Mail […], graag."),
    (Kind::Email, "josé@example.com, <o&m@example.com>; o'neil@münchen.example, \"jan piet\"@example.com", "[…], <[…]>; […], […]"),
    (Kind::Email, "bounce+jan=example.com@example.org aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@example.org", "[…] […]"),
    (Kind::Email, "a@example.com/b@example.org|c@example.net-d@example.nl", "[…][…][…]"),
    (Kind::Email, "Bel📧jan@example.com, 𠀀@example.com", "Bel📧[…], […]"),
    (Kind::Email, "<b>Van jan😀@example.com</b>", "<b>Van […]</b>"),
    (Kind::Email, "Van \"jan@example.org \\\"piet\\\"\"@example.com", "Van […]"),
    (Kind::Phone, "06-12345678, +31 6 12345678 020-1234567", "[…], […] […]"),
    (Kind::Phone, "(020) 123 45 67, 0318 - 123456, 06.12.34.56.78, +31 (0)6 12345678", "[…], […], […], […]"),
    (Kind::Card, "4111 1111 1111 1111 12/28, 378282246310005", "[…] 12/28, […]"),
    (Kind::Card, "4111 1111 1111 1111 123", "[…] 123"),
    (Kind::Card, "VISA4111111111111111", "VISA[…]"),
    (Kind::Card, "Kassa 1234 4111 1111 1111 1111", "Kassa 1234 […]"),
    (Kind::Card, "Ref 4008 4111 1111 1111 1111", "Ref […]"),
    (Kind::Address, "Dorpsstraat 12a, 1234 AB Utrecht, 1234AB 56 en 3 mei", "[…] Utrecht, […] en 3 mei"),
    (Kind::Address, "12, 1234ab en 1234AB 10:30", "[…] en […] 10:30"),
    (Kind::Password, "Wachtwoord: Welkom01!", "Wachtwoord: […]"),
    (Kind::Password, "ww Welkom01, pincode 1234", "ww […] pincode […]"),
    (Kind::Password, "Wifi-wachtwoord voor gasten = geheim", "Wifi-wachtwoord voor gasten = […]"),
    (Kind::Password, "mot de passe : bonjour", "mot de passe : […]"),
    (Kind::Password, "password was reset to Summer2026", "password was reset to […]"),
    (Kind::Password, "{\"password\":\"a b\",\"user\":\"jan\"}", "{\"password\":[…],\"user\":\"jan\"}"),
    (Kind::Password, "pw=ab<c&d", "pw=[…]"),
    (Kind::Password, "wachtwoord: 'een lange zin'", "wachtwoord: […]"),
    (Kind::Password, "Password is Summer", "Password is […]"),
    (Kind::Password, "wachtwoord gezet op Zomer", "wachtwoord gezet op […]"),
    (Kind::Password, "wachtwoord is gewijzigd in Zomer", "wachtwoord is gewijzigd in […]"),
    (Kind::Password, "{'password':'a b','user':'jan'}", "{'password':[…],'user':'jan'}"),
    (Kind::Password, "password: \"a b\\\\\" en", "password: […] en"),
    (Kind::Password, "wachtwoord: 'a b',c'd e", "wachtwoord: […] e"),
    (Kind::Password, "{\"password\":\"a\\\"b c\",\"x\":1}", "{\"password\":[…],\"x\":1}"),
    (Kind::Password, "{\\\"password\\\":\\\"a b\\\",\\\"x\\\":1}", "{\\\"password\\\":[…],\\\"x\\\":1}"),
    (Kind::Key, "9e107d9d372bb6826bd81d3542a419d6 of ab3de-f6g7h-i8j9k-l0m1n-o2p3q", "[…] of […]"),
    (Kind::Key, "whsec_a1b2c3d4e5f6g7h8, AKIAIOSFODNN7EXAMPLE", "[…], […]"),
    (Kind::Key, "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", "[…]"),
    (Kind::Key, "https://example.com/s/aB3dE5fG7hI9jK1lM3nO5pQ7?web=1", "https://example.com/s/[…]?web=1"),
    (Kind::Key, "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY----- klaar", "[…] klaar"),
    (Kind::Bank, "NL91 ABNA 0417 1643 00 EN MEER", "[…] EN MEER"),
    (Kind::Bank, "NL91ABNA0417164301 250.00, DE89370400440532013001", "[…] 250.00, DE89370400440532013001"),
    (Kind::Bank, "LV81BANK0000435195001, NL91 ABNA 0417 1643 000, NL91 ABNA 0417 1643 0 250.00", "[…], […], […] 250.00"),
    (Kind::Bank, "GB29 NWBK 6016 1331 9268 19 250.00", "[…] 250.00"),
    (Kind::Name, "Voor- en achternaam\nJan de Vries\nAfdeling\nFinance", "Voor- en achternaam\n[…]\nAfdeling\nFinance"),
    (Kind::Name, "Name of the new employee: Jane Doe", "Name of the new employee: […]"),
    (Kind::Name, "Gebeld door M.M. Mann en J. de Vries", "Gebeld door […] en […]"),
    (Kind::Name, "mevr. Mann-de Boer en dhr. dr. K. Jansen", "mevr. […] en dhr. dr. […]"),
    (Kind::Name, "Mijn naam is niet Jan. mijn naam is Piet Jansen", "Mijn naam is niet […]. mijn naam is […]"),
    (Kind::Name, "Full name:\tJane Doe", "Full name:\t[…]"),
    (Kind::Name, "Vraag van onze ICT (Pieter Jansen)", "Vraag van onze ICT ([…])"),
    (Kind::Name, "Afspraak Jan Jaap van den Hoek morgen", "Afspraak […] morgen"),
    (Kind::Name, "Dirk Kriekaard en Mark Bakker belden", "[…] en […] belden"),
    (Kind::Name, "Van: Pieter Jansen\nAan: Fatima Yilmaz; Kees de Boer\nOnderwerp: test", "Van: […]\nAan: […]; […]\nOnderwerp: test"),
    (Kind::Name, "Goedemiddag Rik en Fethi, zie screenshot", "Goedemiddag […] en […], zie screenshot"),
    (Kind::Name, "Gesproken met De Vries en Van der Berg", "Gesproken met […] en […]"),
    (Kind::Name, "Jansen, Pieter heeft geen toegang", "[…] heeft geen toegang"),
    (Kind::Name, "Naam\npieter jansen\nVoor José Muñoz", "Naam\n[…]\nVoor […]"),
    (Kind::Name, "ziekmelding pieter jansen, hoi fatima", "ziekmelding […], hoi […]"),
    (Kind::Name, "PIETER JANSEN KAN NIET INLOGGEN", "[…] KAN NIET INLOGGEN"),
    (Kind::Name, "Dirk Kriekaard belde. Laptop van kriekaard is stuk", "[…] belde. Laptop van […] is stuk"),
    (Kind::Name, "Mark Bakker belt de bakker. Bakker wil een markering", "[…] belt de bakker. […] wil een markering"),
    (Kind::Name, "Het werkt.Pieter Jansen belde", "Het werkt.[…] belde"),
    (Kind::Id, "Patiëntnummer: 556677, dossiernr. 12.345 en cliëntnummer c-00123", "Patiëntnummer: […], dossiernr. […] en cliëntnummer […]"),
    (Kind::Id, "Patiëntnr. Cl-00123", "Patiëntnr. […]"),
    (Kind::Id, "Arts, BIG 19012345601, AGB-code 01012345", "Arts, BIG […], AGB-code […]"),
    (Kind::Bank, "DE89 3704 0044 0532 0130 00 FR14 2004 1010 0505 0001 3M02 606 NL91 ABNA 0417 1643 00", "[…] […] […]"),
    // Written in ways that look the same.
    (Kind::Id, "123\u{a0}456\u{a0} 782, 1234\u{ad}56782, 1234\u{2011}56\u{2011}782, 123\u{202f}456\u{2009}782", "[…], […], […], […]"),
    (Kind::Email, "Contact—jan-piet@example.com, jan\u{2011}piet@example.com", "Contact—[…], […]"),
    (Kind::Date, "3\u{2011}mei\u{2011}1980, 3–mei–1980 en 3—mei—1980", "[…], […] en […]"),
    (Kind::Phone, "\u{202a}+31\u{a0}6\u{a0}12345678\u{202c}", "\u{202a}[…]\u{202c}"),
];

#[test]
fn details_are_hidden_without_the_text_around_them() {
    for (kind, text, expected) in FOUND {
        assert_eq!(hidden(*kind, "NL", text), *expected, "{kind:?}: {text}");
    }
}

#[rustfmt::skip]
const FOUND_IN_COUNTRY: &[(Kind, &str, &str, &str)] = &[
    (Kind::Address, "NL", "Storing op de Dorpsstraat 12", "Storing op de […]"),
    (Kind::Address, "NL", "Adres: Van der Helststraat 3, graag", "Adres: […], graag"),
    (Kind::Address, "NL", "Printer bij Lange Meent 12, 3011 JD Rotterdam", "Printer bij […] Rotterdam"),
    (Kind::Address, "HK", "5 Google Drive accounts", "5 Google Drive accounts"),
    (Kind::Address, "DE", "Störung in der Hauptstraße 5, 10115 Berlin", "Störung in der […] Berlin"),
    (Kind::Address, "NL", "DIMM 1; 4096 MB, slot 2", "DIMM 1; 4096 MB, slot 2"),
    (Kind::Address, "NL", "Kantoor aan 't Goylaan 12", "Kantoor aan […]"),
    (Kind::Address, "DE", "AM WALD 5 10115 BERLIN", "[…] BERLIN"),
    (Kind::Phone, "NL", "06-12345678 020-1234567 0612345678 en 0201234567", "[…] […] […] en […]"),
    (Kind::Phone, "NL", "0612345678 01-02-2026 10:30", "[…] 01-02-2026 10:30"),
    (Kind::Address, "NZ", "12 Kowhai Drive, Wellington 6011", "[…], Wellington […]"),
    (Kind::Address, "NZ", "3 Shared Drive mappings, 5 Google Drive accounts in 2026", "3 Shared Drive mappings, 5 Google Drive accounts in 2026"),
];

#[test]
fn the_words_in_front_and_the_town_stay() {
    for (kind, country, text, expected) in FOUND_IN_COUNTRY {
        assert_eq!(hidden(*kind, country, text), *expected, "{kind:?}: {text}");
    }
}

#[rustfmt::skip]
const LEFT_ALONE: &[(Kind, &str)] = &[
    (Kind::Id, "123456789, 0612345678 en /persons/id/3fa85f64-5717-4562-b3fc-123456782abc"),
    (Kind::Date, "Versie 10.0.12 op 192.168.1.10, 5 maybe, 99-99-2020"),
    (Kind::Email, "@example.com, a@example"),
    (Kind::Phone, "I 2612 001 op 01-02-2026 10:30, 06-12-2026 10:30"),
    (Kind::Card, "/id/3fa85f64-4111-1111-1111-111111111111, unid=a4111111111111111b3fa85f64571745"),
    (Kind::Card, "4111111111111112, IMEI 356938035643809"),
    (Kind::Address, "1024 MB in 2026 en 2025 SS, 4 1024mb"),
    (Kind::Password, "Het wachtwoord is verlopen op 22-12-2026. Mijn wachtwoord vergeten! WW-uitkering, PIN op printer2, wachtwoord KeePass. The password is in Outlook, wachtwoord is op SharePoint"),
    (Kind::Key, "Personeelsnummer 00123456, 123456789012345678901234567890"),
    (Kind::Key, "meervoudigepersoonlijkheidsstoornis Rechtsschutzversicherungsgesellschaften =============================="),
    (Kind::Key, "/Users/Jan/Documents2/Project2026/Factuur12.pdf IMG_20261223_112233_Schermafbeelding.png"),
    (Kind::Key, "https://example.com/articles/how-to-reset-5-printers-today-2026 Microsoft.WindowsDesktop.App.Runtime.8.0.11"),
    (Kind::Key, "/id/3fa85f64-5717-4562-b3fc-2c963f66afa6/x"),
    (Kind::Name, "Voor- en achternaam\n\nPersoneelsnummer\n12345"),
    (Kind::Name, "A. Laptop\nB. Muis"),
    (Kind::Name, "Acme B.V. Amsterdam, Naam printer: HP-01"),
    (Kind::Name, "Naam: Printer 3\nDe heer is boos"),
    (Kind::Name, "Microsoft Teams start niet op Windows Server, Google Chrome en Adobe Acrobat ook niet"),
    (Kind::Name, "Gemeente Den Haag, Hoek van Holland, Capelle aan den IJssel en het Rode Kruis Ziekenhuis"),
    (Kind::Name, "Vraag van Van Oord B.V. en het Albert Schweitzer Ziekenhuis"),
    (Kind::Name, "Kan de printer weg? Mark de mail als gelezen. Will Microsoft fix this?"),
    (Kind::Name, "Beste Servicedesk, Medewerker Portaal is traag. Active Directory ook."),
    (Kind::Name, "Zie /home/pieter/jansen, Jan-Jansen.pdf of https://pieter.example/jan-jansen"),
    (Kind::Id, "Klantnummer 12345, dossier 2026, client ID 12345, cliëntnummer per 01-01-2026 verplicht"),
    (Kind::Id, "Big 2026 plans"),
];

#[test]
fn what_only_looks_like_a_detail_stays() {
    for (kind, text) in LEFT_ALONE {
        assert_eq!(hidden(*kind, "NL", text), *text, "{kind:?}");
    }
}
