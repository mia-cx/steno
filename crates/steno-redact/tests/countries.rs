//! Made-up or published examples per kind and country, from topdesk-mcp. The numbers have a right check digit.

mod common;

use common::hidden;
use steno_redact::{Country, Kind, Redactor};

#[rustfmt::skip]
const EXAMPLES: &[(Kind, &str, &[&str])] = &[
    (Kind::Id, "NL", &["111222333", "1112.22.333", "BSN: 123456789", "paspoort NXR01AB23"]),
    (Kind::Id, "BE", &["85.07.30-033.28"]),
    (Kind::Id, "DE", &["36 574 261 809", "15 070649 C 103", "Personalausweis Nr. T22000129"]),
    (Kind::Id, "FR", &["2 95 10 99 126 111 93"]),
    (Kind::Id, "GB", &["JG 10 37 59 A", "943 476 5919", "passport no. 123456789"]),
    (Kind::Id, "IE", &["6433435F"]),
    (Kind::Id, "ES", &["54362315K", "X2482300W"]),
    (Kind::Id, "PT", &["501 964 843"]),
    (Kind::Id, "IT", &["RCCMNL83S18D969H"]),
    (Kind::Id, "DK", &["211062-5629"]),
    (Kind::Id, "NO", &["151086 95088"]),
    (Kind::Id, "SE", &["880320-0016", "198803200016"]),
    (Kind::Id, "FI", &["131052-308T"]),
    (Kind::Id, "IS", &["450401-3150"]),
    (Kind::Id, "EE", &["36805280109"]),
    (Kind::Id, "LT", &["33309240064"]),
    (Kind::Id, "PL", &["44051401359"]),
    (Kind::Id, "CZ", &["710319/2745"]),
    (Kind::Id, "RO", &["1630615123457"]),
    (Kind::Id, "BG", &["7523169263"]),
    (Kind::Id, "HR", &["33392005961"]),
    (Kind::Id, "RS", &["0101006500006"]),
    (Kind::Id, "GR", &["01013099997"]),
    (Kind::Id, "TR", &["17291716060"]),
    (Kind::Id, "UA", &["1759013776"]),
    (Kind::Id, "RU", &["123456789047", "112-233-445 95"]),
    (Kind::Id, "US", &["536-90-4399", "SSN 536904399"]),
    (Kind::Id, "CA", &["123-456-782"]),
    (Kind::Id, "MX", &["BOXW310820HNERXN09"]),
    (Kind::Id, "BR", &["390.533.447-05"]),
    (Kind::Id, "AR", &["20-05536168-2"]),
    (Kind::Id, "CL", &["12.531.909-2"]),
    (Kind::Id, "AU", &["123 456 782"]),
    (Kind::Id, "NZ", &["49-091-850"]),
    (Kind::Id, "JP", &["1234 5678 9018"]),
    (Kind::Id, "CN", &["360426199101010071"]),
    (Kind::Id, "HK", &["AB987654(3)"]),
    (Kind::Id, "KR", &["971013-9019902"]),
    (Kind::Id, "MY", &["770305-02-1234"]),
    (Kind::Id, "TH", &["1-1120-34563-56-2"]),
    (Kind::Id, "IN", &["2341 2341 2346", "ABCPE1234F"]),
    (Kind::Id, "ZA", &["7503305044089"]),
    (Kind::Id, "IL", &["039337423"]),
    (Kind::Id, "EG", &["29001011234567"]),
    (Kind::Phone, "NL", &["06-12345678", "(020) 123 45 67", "06.12.34.56.78"]),
    (Kind::Phone, "BE", &["0470 12 34 56", "02 123 45 67"]),
    (Kind::Phone, "DE", &["030 123456", "0171/1234567"]),
    (Kind::Phone, "FR", &["01 23 45 67 89"]),
    (Kind::Phone, "GB", &["020 7946 0958", "07700 900123"]),
    (Kind::Phone, "ES", &["612 345 678"]),
    (Kind::Phone, "PT", &["912 345 678"]),
    (Kind::Phone, "IT", &["333 1234567", "06 1234 5678"]),
    (Kind::Phone, "DK", &["12 34 56 78"]),
    (Kind::Phone, "NO", &["412 34 567"]),
    (Kind::Phone, "SE", &["070-123 45 67"]),
    (Kind::Phone, "PL", &["601 234 567"]),
    (Kind::Phone, "CZ", &["601 234 567"]),
    (Kind::Phone, "US", &["(212) 555-0123", "212-555-0123"]),
    (Kind::Phone, "BR", &["(11) 91234-5678"]),
    (Kind::Phone, "AU", &["0412 345 678"]),
    (Kind::Phone, "JP", &["090-1234-5678"]),
    (Kind::Phone, "CN", &["138 1234 5678"]),
    (Kind::Phone, "IN", &["98765 43210"]),
    (Kind::Phone, "HK", &["9123 4567"]),
    (Kind::Phone, "KR", &["010-1234-5678"]),
    (Kind::Phone, "TR", &["0532 123 45 67"]),
    (Kind::Phone, "IL", &["050-123-4567"]),
    (Kind::Bank, "NL", &["NL91 ABNA 0417 1643 00", "rekeningnummer 123456789"]),
    (Kind::Bank, "GB", &["12-34-56 12345678", "sort code 12-34-56"]),
    (Kind::Bank, "PL", &["61 1090 1014 0000 0712 1981 2874"]),
    (Kind::Bank, "US", &["routing number 021000021", "account number: 12345678"]),
    (Kind::Bank, "MX", &["032180000118359719"]),
    (Kind::Bank, "AU", &["062-000 12345678"]),
    (Kind::Bank, "CZ", &["19-2000145399/0800"]),
    (Kind::Bank, "IN", &["HDFC0001234"]),
    (Kind::Bank, "NO", &["8601.11.17947"]),
    (Kind::Bank, "BE", &["539-0075470-34"]),
    (Kind::Card, "NL", &["4111 1111 1111 1111", "CVC 123", "geldig tot 12/28", "kaartnummer 1234 5678"]),
    (Kind::Card, "RU", &["2200 0000 0000 0004"]),
    (Kind::Card, "IN", &["6073 8400 0000 0008"]),
    (Kind::Card, "BE", &["67030000000000003"]),
    (Kind::Card, "TR", &["9792 0300 0000 0000"]),
    (Kind::Address, "NL", &["Dorpsstraat 12a, 1234 AB Utrecht", "Laan van Meerdervoort 55", "Postbus 123"]),
    (Kind::Address, "BE", &["Meir 50, 2000 Antwerpen", "Rue Neuve 12, 1000 Bruxelles"]),
    (Kind::Address, "DE", &["Hauptstraße 5, 10115 Berlin", "Am Markt 5, 10115 Berlin", "Unter den Linden 77, 10117 Berlin", "Goethestr. 12b\nD-60313 Frankfurt"]),
    (Kind::Address, "AT", &["Mariahilfer Straße 12, 1060 Wien"]),
    (Kind::Address, "CH", &["Bahnhofplatz 1, 8001 Zürich"]),
    (Kind::Address, "FR", &["12 rue de la paix, 75002 Paris", "12 bis, rue de l'église, 75002 Paris", "5 place Bellecour, 69002 Lyon"]),
    (Kind::Address, "ES", &["Calle Mayor 5, 28013 Madrid", "C/ Mayor, 5"]),
    (Kind::Address, "PT", &["Rua Augusta 100, 1100-053 Lisboa"]),
    (Kind::Address, "IT", &["Via Roma 12, 00184 Roma", "Piazza San Marco 1"]),
    (Kind::Address, "GB", &["221B Baker Street, London NW1 6XE", "4 Privet Drive, Little Whinging, RG12 1AA"]),
    (Kind::Address, "IE", &["12 O'Connell Street, Dublin D02 X285"]),
    (Kind::Address, "US", &["1600 Pennsylvania Ave NW, Washington, DC 20500", "1 Infinite Loop, Cupertino, CA 95014", "350 5th Avenue, New York, NY 10118", "PO Box 55"]),
    (Kind::Address, "CA", &["111 Wellington Street, Ottawa ON K1A 0A9"]),
    (Kind::Address, "AU", &["1 Macquarie Street, Sydney NSW 2000"]),
    (Kind::Address, "DK", &["Vesterbrogade 3, 1620 København"]),
    (Kind::Address, "NO", &["Karl Johans gate 1, 0154 Oslo"]),
    (Kind::Address, "SE", &["Drottninggatan 5, 111 51 Stockholm"]),
    (Kind::Address, "FI", &["Mannerheimintie 5, 00100 Helsinki"]),
    (Kind::Address, "PL", &["ul. Marszałkowska 10/5, 00-590 Warszawa"]),
    (Kind::Address, "CZ", &["Vinohradská 12, 120 00 Praha", "Václavské náměstí 1, 110 00 Praha"]),
    (Kind::Address, "HU", &["Kossuth utca 5, 1055 Budapest"]),
    (Kind::Address, "RO", &["Strada Victoriei 12, 010063 București"]),
    (Kind::Address, "HR", &["Ilica 5, 10000 Zagreb"]),
    (Kind::Address, "GR", &["Οδός Ερμού 5, 105 63 Αθήνα"]),
    (Kind::Address, "TR", &["Atatürk Caddesi No: 5, 34000 Istanbul"]),
    (Kind::Address, "RU", &["ул. Ленина, д. 5"]),
    (Kind::Address, "UA", &["вул. Хрещатик, 22"]),
    (Kind::Address, "CN", &["北京市长安街10号"]),
    (Kind::Address, "JP", &["〒100-0001 東京都千代田区千代田1-1"]),
    (Kind::Address, "KR", &["세종대로 110"]),
    (Kind::Address, "BR", &["Avenida Paulista 1578, 01310-200 São Paulo"]),
    (Kind::Address, "ID", &["Jalan Sudirman No. 5, 10220 Jakarta"]),
    (Kind::Address, "IN", &["12, MG Road, Bengaluru"]),
    (Kind::Address, "IL", &["רחוב הרצל 5"]),
    (Kind::Address, "EG", &["شارع التحرير 12"]),
    (Kind::Address, "VN", &["12 đường Lê Lợi"]),
    (Kind::Address, "TH", &["99 ถนนสุขุมวิท"]),
    (Kind::Address, "NZ", &["12 Queen Street, Auckland 1010"]),
    (Kind::Address, "ZA", &["5 Long Street, Cape Town 8001"]),
    (Kind::Address, "MX", &["Av. Reforma 222, 06600 Ciudad"]),
    (Kind::Date, "NL", &["3 mei 1980", "22-12-2026"]),
    (Kind::Date, "DE", &["3. März 1980", "24. Dez."]),
    (Kind::Date, "FR", &["1er août 1980"]),
    (Kind::Date, "ES", &["3 de mayo de 1980"]),
    (Kind::Date, "PT", &["3 de outubro de 1980"]),
    (Kind::Date, "US", &["12/31/2026"]),
    (Kind::Date, "PL", &["3 maja 1980"]),
    (Kind::Date, "HU", &["1980. május 3."]),
    (Kind::Date, "RU", &["3 мая 1980"]),
    (Kind::Date, "JP", &["1980年5月3日"]),
    (Kind::Date, "KR", &["1980년 5월 3일"]),
    (Kind::Date, "FI", &["3. toukokuuta 1980"]),
    (Kind::Date, "TR", &["3 Ağustos 1980"]),
];

#[test]
fn each_countrys_details_are_hidden() {
    for (kind, country, texts) in EXAMPLES {
        for text in *texts {
            let hidden = hidden(*kind, country, text);
            assert!(hidden.contains("[…]"), "{kind:?} {country}: {text}");
            // The word that says what it is stays, and so does the town of an address.
            assert!(!hidden.contains(|left: char| left.is_ascii_digit()), "{kind:?} {country}: {text} became {hidden}");
        }
    }
}

#[rustfmt::skip]
const LOOKS_LIKE_ONE: &[&str] = &[
    "Onderweg 5 minuten",
    "Via Teams 365 en via Outlook 2016",
    "I 2612 001 en 2612-001 Printer kapot",
    "3 Shared Drive mappings",
    "5 Google Drive accounts",
    "Laptop T14 2024, W10 8GB",
    "ID 12345, OK 20000",
    "Storing 12, Melding 5, Installatie 3",
    "Notepad 3, iPad 2",
    "Printer 4 op kamer 12",
    "Windows 10 Pro 22H2",
    "2026 Nieuwe gebruikers",
    "Van Dijk 3 tickets",
    "Office 365 E3",
    "Start 10:30, stop 11:45",
    "Mijn weg 5",
    "12 Active Directory accounts",
    "Error 500 at Main Road",
    "Personeelsnummer 00123456",
    "PN 12345678",
    "Version 10.0.19045.3803",
    "192.168.1.10",
    "0x80070005",
    "order 4500012345",
    "Asset PC-00123, SN 5CG1234XYZ",
    "Kamer 2.14 op verdieping 2",
    "10.000 mails in 5 dagen",
    "ticket 2612 001 van 5 maybe",
    "KB5034441",
    "telefoon doet het niet, 3 keer geprobeerd",
    "Mijn pas werkt niet",
    "kaart 3 is kapot",
    "account 12 users",
    "Het paspoort is verlopen",
    "exp. 5 stuks",
    "tel 3 dozen",
    "IMEI 356938035643809",
    "MAC 00:1A:2B:3C:4D:5E",
    "CHG 2026-001",
];

#[test]
fn what_only_looks_like_a_dutch_detail_stays() {
    for kind in [Kind::Id, Kind::Phone, Kind::Bank, Kind::Card, Kind::Address, Kind::Date] {
        for text in LOOKS_LIKE_ONE {
            assert_eq!(hidden(kind, "NL", text), *text, "{kind:?}");
        }
    }
}

#[test]
fn only_the_chosen_countries_count() {
    assert_eq!(hidden(Kind::Id, "NL", "536-90-4399"), "536-90-4399");
    assert_eq!(hidden(Kind::Date, "NL", "12/31/2026"), "12/31/2026");
    // These say which country they're from.
    let mut session = Redactor::new(&[Kind::Phone, Kind::Bank], &[]).session();
    assert_eq!(session.hide("+44 20 7946 0958, DE89 3704 0044 0532 0130 00"), "[phone number 1], [bank account 1]");
}

#[test]
fn every_country_can_be_chosen_together() {
    let mut session = Redactor::new(&Kind::ALL, Country::ALL).session();
    let text = "Ada Lovelace, SSN 536-90-4399, 1 Infinite Loop, Cupertino, CA 95014";
    let hidden = session.hide(text);
    assert_eq!(hidden, "[person 1], SSN [ID number 1], [address 1], Cupertino, [address 2]");
    assert_eq!(session.restore(&hidden), text);
}
