//! What dates and addresses look like per language.

/// The words to know in a language, each a pattern. Streets come from what people write in front of a house number.
pub struct Language {
    pub code: &'static str,
    /// The names of the months, long and short, in every form a date can have.
    pub months: &'static str,
    /// These close the word a street is written as, such as Dorpsstraat.
    pub ends: &'static str,
    /// The same, but these end other words too, so they need a capital in front.
    pub capital_ends: &'static str,
    /// Words in front of the name.
    pub starts: &'static str,
    /// Words behind the name.
    pub last: &'static str,
    /// In front of the name, but ordinary words as well, so these need a postcode.
    pub loose: &'static str,
    /// A whole address, for scripts without capitals or without spaces.
    pub addresses: &'static str,
}

const NONE: Language =
    Language { code: "", months: "", ends: "", capital_ends: "", starts: "", last: "", loose: "", addresses: "" };

#[rustfmt::skip]
pub const LANGUAGES: &[Language] = &[
    Language { code: "en", months: "january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sep|oct|nov|dec", ..NONE },
    Language { code: "nl", months: "januari|februari|maart|april|mei|juni|juli|augustus|september|oktober|november|december|jan|feb|mrt|apr|jun|jul|aug|sep|okt|nov|dec", ends: "straat|laan|plein|gracht|steeg|singel", capital_ends: "weg|dreef|kade|dijk|hof|markt|baan", starts: "laan|plein", ..NONE },
    Language { code: "fr", months: "janvier|février|mars|avril|mai|juin|juillet|août|septembre|octobre|novembre|décembre|janv|févr|avr|juil|sept|oct|nov|déc", starts: r"rue|avenue|av\.|boulevard|bd\.?|chemin|impasse|allées?|quai|faubourg|chaussée|sentier|ruelle", loose: "route|place|cours|square|passage|cité|villa", ..NONE },
    Language { code: "de", months: "januar|februar|märz|april|mai|juni|juli|august|september|oktober|november|dezember|jan|feb|mär|apr|jun|jul|aug|sep|okt|nov|dez|sept", ends: r"stra(?:ß|ss)e|str\.|gasse", capital_ends: "weg|platz|allee|ufer|damm|chaussee|ring|markt|hof", starts: "stra(?:ß|ss)e", last: r"stra(?:ß|ss)e|str\.|platz|allee|damm|ufer", loose: "(?-i:Am|An der|Auf der|Im|In der|Zum|Zur|Unter den|AM|AN DER|AUF DER|IM|IN DER|ZUM|ZUR|UNTER DEN)", ..NONE },
    Language { code: "lb", months: "januar|februar|mäerz|abrëll|mee|juni|juli|august|september|oktober|november|dezember|jan|feb|mäe|abr|jun|jul|aug|sep|okt|nov|dez", starts: "rue|avenue|boulevard", ends: "strooss", ..NONE },
    Language { code: "it", months: "gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre|gen|feb|mar|apr|mag|giu|lug|ago|set|ott|nov|dic", starts: r"viale|piazza|piazzale|vicolo|lungomare|p\.za|v\.le", loose: "via|corso|largo|strada|contrada|vico", ..NONE },
    Language { code: "es", months: "enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre|ene|feb|mar|abr|may|jun|jul|ago|sept|oct|nov|dic", starts: r"calle|c/|avenida|avda\.?|paseo|carretera|ctra\.?|callejón|calzada|jirón|jr\.", loose: r"plaza|camino|ronda|carrera|cra\.?|av\.|pasaje", ..NONE },
    Language { code: "ca", months: "gener|febrer|març|abril|maig|juny|juliol|agost|setembre|octubre|novembre|desembre|d’abril|d’agost|d’octubre|gen|febr|abr|jul|ag|set|oct|nov|des|d’abr|d’ag|d’oct", starts: "carrer|passeig|avinguda|plaça", ..NONE },
    Language { code: "pt", months: "janeiro|fevereiro|março|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro|jan|fev|mar|abr|mai|jun|jul|ago|set|out|nov|dez", starts: r"rua|avenida|travessa|alameda|praça|estrada|rodovia|r\.", loose: r"largo|av\.|beco|calçada", ..NONE },
    Language { code: "da", months: "januar|februar|marts|april|maj|juni|juli|august|september|oktober|november|december|jan|feb|mar|apr|jun|jul|aug|sep|okt|nov|dec", ends: "gade", capital_ends: "vej|allé|plads|stræde|torv", last: "vej|gade|allé|plads|boulevard", ..NONE },
    Language { code: "nb", months: "januar|februar|mars|april|mai|juni|juli|august|september|oktober|november|desember|jan|feb|mar|apr|jun|jul|aug|sep|okt|nov|des", ends: "gata|gaten|veien", capital_ends: "vei|gate|plass|allé", last: "gate|vei|plass|allé", ..NONE },
    Language { code: "sv", months: "januari|februari|mars|april|maj|juni|juli|augusti|september|oktober|november|december|jan|feb|apr|aug|sep|okt|nov|dec", ends: "gatan|vägen|gränd", capital_ends: "torget|stigen|allén|backen|plan", last: "gata|väg|torg|gränd", ..NONE },
    Language { code: "fi", months: "tammikuu|helmikuu|maaliskuu|huhtikuu|toukokuu|kesäkuu|heinäkuu|elokuu|syyskuu|lokakuu|marraskuu|joulukuu|tammikuuta|helmikuuta|maaliskuuta|huhtikuuta|toukokuuta|kesäkuuta|heinäkuuta|elokuuta|syyskuuta|lokakuuta|marraskuuta|joulukuuta|tammi|helmi|maalis|huhti|touko|kesä|heinä|elo|syys|loka|marras|joulu", ends: "katu|kuja", capital_ends: "tie|polku|kaari|raitti|aukio|ranta", last: "katu|tie", ..NONE },
    Language { code: "is", months: "janúar|febrúar|mars|apríl|maí|júní|júlí|ágúst|september|október|nóvember|desember|jan|feb|mar|apr|jún|júl|ágú|sep|okt|nóv|des", ends: "stræti|vegur", capital_ends: "gata|braut|vogur", ..NONE },
    Language { code: "et", months: "jaanuar|veebruar|märts|aprill|mai|juuni|juuli|august|september|oktoober|november|detsember|jaan|veebr|apr|aug|sept|okt|nov|dets", last: r"tänav|tn\.?|maantee|mnt\.?|puiestee|pst\.?", ..NONE },
    Language { code: "lv", months: "janvāris|februāris|marts|aprīlis|maijs|jūnijs|jūlijs|augusts|septembris|oktobris|novembris|decembris|janv|febr|apr|jūn|jūl|aug|sept|okt|nov|dec", last: "iela|bulvāris|prospekts|gatve", ..NONE },
    Language { code: "lt", months: "sausis|vasaris|kovas|balandis|gegužė|birželis|liepa|rugpjūtis|rugsėjis|spalis|lapkritis|gruodis|sausio|vasario|kovo|balandžio|gegužės|birželio|liepos|rugpjūčio|rugsėjo|spalio|lapkričio|gruodžio", last: r"gatvė|g\.|prospektas|pr\.|alėja", ..NONE },
    Language { code: "pl", months: "styczeń|luty|marzec|kwiecień|maj|czerwiec|lipiec|sierpień|wrzesień|październik|listopad|grudzień|stycznia|lutego|marca|kwietnia|maja|czerwca|lipca|sierpnia|września|października|listopada|grudnia|sty|lut|mar|kwi|cze|lip|sie|wrz|paź|lis|gru", starts: r"ul\.|ulica|al\.|aleja|aleje|pl\.|plac|os\.|osiedle|rondo", ..NONE },
    Language { code: "cs", months: "leden|únor|březen|duben|květen|červen|červenec|srpen|září|říjen|listopad|prosinec|ledna|února|března|dubna|května|června|července|srpna|října|listopadu|prosince|led|úno|bře|dub|kvě|čvn|čvc|srp|zář|říj|lis|pro", starts: r"ul\.|ulice|náměstí|nám\.|třída", last: "ulice|náměstí|třída|nábřeží", ..NONE },
    Language { code: "sk", months: "január|február|marec|apríl|máj|jún|júl|august|september|október|november|december|januára|februára|marca|apríla|mája|júna|júla|augusta|septembra|októbra|novembra|decembra|jan|feb|mar|apr|aug|sep|okt|nov|dec", starts: r"ul\.|ulica|námestie|trieda", last: "ulica|námestie|trieda|cesta", ..NONE },
    Language { code: "hu", months: "január|február|március|április|május|június|július|augusztus|szeptember|október|november|december|jan|febr|márc|ápr|máj|jún|júl|aug|szept|okt|nov|dec", last: r"utca|u\.|út|útja|körút|tér|köz|sétány|rakpart", ..NONE },
    Language { code: "ro", months: "ianuarie|februarie|martie|aprilie|mai|iunie|iulie|august|septembrie|octombrie|noiembrie|decembrie|ian|feb|mar|apr|iun|iul|aug|sept|oct|nov|dec", starts: r"strada|str\.|bulevardul|bd\.|b-dul|calea|aleea|șoseaua|piața|splaiul", ..NONE },
    Language { code: "bg", months: "януари|февруари|март|април|май|юни|юли|август|септември|октомври|ноември|декември", starts: r"ул\.|улица|бул\.|булевард|пл\.", ..NONE },
    Language { code: "ru", months: "январь|февраль|март|апрель|май|июнь|июль|август|сентябрь|октябрь|ноябрь|декабрь|января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря|янв|февр|апр|авг|сент|окт|нояб|дек|мар|июн|июл", starts: r"ул\.|улица|просп(?:\.|ект)|пр-?т|пер(?:\.|еулок)|бульвар|площадь|шоссе", ..NONE },
    Language { code: "hr", months: "siječanj|veljača|ožujak|travanj|svibanj|lipanj|srpanj|kolovoz|rujan|listopad|studeni|prosinac|siječnja|veljače|ožujka|travnja|svibnja|lipnja|srpnja|kolovoza|rujna|listopada|studenoga|prosinca|sij|velj|ožu|tra|svi|lip|srp|kol|ruj|lis|stu|pro", starts: r"ulica|ul\.|trg|avenija", last: r"ulica|ul\.|cesta|avenija|trg", ..NONE },
    Language { code: "sl", months: "januar|februar|marec|april|maj|junij|julij|avgust|september|oktober|november|december|jan|feb|mar|apr|jun|jul|avg|sep|okt|nov|dec", starts: "ulica|trg", last: r"ulica|ul\.|cesta|c\.|trg|pot", ..NONE },
    Language { code: "sr-Latn", months: "januar|februar|mart|april|maj|jun|jul|avgust|septembar|oktobar|novembar|decembar|jan|feb|mar|apr|avg|sep|okt|nov|dec", starts: r"ulica|ul\.|trg|avenija", last: r"ulica|ul\.|cesta|avenija|trg", ..NONE },
    Language { code: "sr", months: "јануар|фебруар|март|април|мај|јун|јул|август|септембар|октобар|новембар|децембар|јан|феб|мар|апр|авг|сеп|окт|нов|дец", starts: r"улица|ул\.|булевар|трг", last: "улица|булевар", ..NONE },
    Language { code: "bs", months: "januar|februar|mart|april|maj|juni|juli|august|septembar|oktobar|novembar|decembar|jan|feb|mar|apr|jun|jul|aug|sep|okt|nov|dec", starts: r"ulica|ul\.|trg|avenija", last: r"ulica|ul\.|cesta|avenija|trg", ..NONE },
    Language { code: "mk", months: "јануари|февруари|март|април|мај|јуни|јули|август|септември|октомври|ноември|декември|јан|фев|мар|апр|јун|јул|авг|сеп|окт|ное|дек", starts: r"ул\.|улица|бул\.", ..NONE },
    Language { code: "sq", months: "janar|shkurt|mars|prill|maj|qershor|korrik|gusht|shtator|tetor|nëntor|dhjetor|jan|shk|mar|pri|qer|korr|gush|sht|tet|nën|dhj", starts: r"rruga|rr\.|bulevardi|sheshi", ..NONE },
    Language { code: "el", months: "ιανουαρίου|φεβρουαρίου|μαρτίου|απριλίου|μαΐου|ιουνίου|ιουλίου|αυγούστου|σεπτεμβρίου|οκτωβρίου|νοεμβρίου|δεκεμβρίου|ιαν|φεβ|μαρ|απρ|μαΐ|ιουν|ιουλ|αυγ|σεπ|οκτ|νοε|δεκ", starts: r"οδός|λεωφ(?:\.|όρος)|πλ(?:\.|ατεία)", ..NONE },
    Language { code: "tr", months: "ocak|şubat|mart|nisan|mayıs|haziran|temmuz|ağustos|eylül|ekim|kasım|aralık|oca|şub|mar|nis|may|haz|tem|ağu|eyl|eki|kas|ara", last: r"caddesi|cad\.|sokak|sokağı|sok\.|sk\.|bulvarı|blv\.|meydanı", ..NONE },
    Language { code: "mt", months: "jannar|frar|marzu|april|mejju|ġunju|lulju|awwissu|settembru|ottubru|novembru|diċembru|jan|fra|mar|apr|mej|ġun|lul|aww|set|ott|nov|diċ", ..NONE },
    Language { code: "uk", months: "січень|лютий|березень|квітень|травень|червень|липень|серпень|вересень|жовтень|листопад|грудень|січня|лютого|березня|квітня|травня|червня|липня|серпня|вересня|жовтня|листопада|грудня|січ|лют|бер|квіт|трав|черв|лип|серп|вер|жовт|лист|груд", starts: r"вул\.|вулиця|просп(?:\.|ект)|бульвар|площа|пров(?:\.|улок)", ..NONE },
    Language { code: "kk", months: "қаңтар|ақпан|наурыз|сәуір|мамыр|маусым|шілде|тамыз|қыркүйек|қазан|қараша|желтоқсан|қаң|ақп|нау|сәу|мам|мау|шіл|там|қыр|қаз|қар|жел", ..NONE },
    Language { code: "ja", addresses: r#"\p{Han}[\p{Han}\p{Hiragana}\p{Katakana}ー]{1,12}(?:\d{1,3}丁目)?\d{1,3}(?:[-−－番地の]{1,2}\d{1,4}){1,2}号?"#, ..NONE },
    Language { code: "zh", months: "一月|二月|三月|四月|五月|六月|七月|八月|九月|十月|十一月|十二月", addresses: r#"\p{Han}{2,12}(?:路|街|大道|巷|弄|胡同|段) ?\d{1,5}(?:[号號弄]|-\d{1,4})(?:\d{1,4}(?:[樓楼室号號]))*"#, ..NONE },
    Language { code: "zh-Hant", addresses: r#"\p{Han}{2,12}(?:路|街|大道|巷|弄|胡同|段) ?\d{1,5}(?:[号號弄]|-\d{1,4})(?:\d{1,4}(?:[樓楼室号號]))*"#, ..NONE },
    Language { code: "ko", addresses: r#"(\p{Hangul}{1,12}\d{0,3}(?:로|길) ?\d{1,4}(?:-\d{1,3})?)(?:[^\d월일년]|$)"#, ..NONE },
    Language { code: "ms", months: "januari|februari|mac|april|mei|jun|julai|ogos|september|oktober|november|disember|jan|feb|apr|jul|ogo|sep|okt|nov|dis", starts: r"jalan|jln\.?|lorong|persiaran|lebuh", ..NONE },
    Language { code: "id", months: "januari|februari|maret|april|mei|juni|juli|agustus|september|oktober|november|desember|jan|feb|mar|apr|jun|jul|agu|sep|okt|nov|des", starts: r"jalan|jl\.?|jln\.?|gang", ..NONE },
    Language { code: "th", months: "มกราคม|กุมภาพันธ์|มีนาคม|เมษายน|พฤษภาคม|มิถุนายน|กรกฎาคม|สิงหาคม|กันยายน|ตุลาคม|พฤศจิกายน|ธันวาคม|เม.ย", addresses: r#"\d{1,4}(?:/\d{1,4})? ?(?:ถนน|ถ\.|ซอย|ซ\.)[\p{Thai}]{1,30}(?: ?\d{1,3})?"#, ..NONE },
    Language { code: "vi", months: "tháng 1|tháng 2|tháng 3|tháng 4|tháng 5|tháng 6|tháng 7|tháng 8|tháng 9|tháng 10|tháng 11|tháng 12|thg 1|thg 2|thg 3|thg 4|thg 5|thg 6|thg 7|thg 8|thg 9|thg 10|thg 11|thg 12", starts: "đường|phố|ngõ", ..NONE },
    Language { code: "fil", months: "enero|pebrero|marso|abril|mayo|hunyo|hulyo|agosto|setyembre|oktubre|nobyembre|disyembre|ene|peb|mar|abr|may|hun|hul|ago|set|okt|nob|dis", ..NONE },
    Language { code: "hi", months: "जनवरी|फ़रवरी|अप्रैल|मई|अगस्त|सितंबर|अक्टूबर|नवंबर|दिसंबर|जन॰|अग॰|अक्टू॰|नव॰", addresses: r#"\d{1,4},? (?:\p{Devanagari}[\p{L}\p{M}]{0,20} ){1,3}(?:मार्ग|रोड|नगर)"#, ..NONE },
    Language { code: "ur", months: "جنوری|فروری|مارچ|اپریل|مئی|جون|جولائی|اگست|ستمبر|اکتوبر|نومبر|دسمبر", ..NONE },
    Language { code: "si", months: "නවම්|බක්|වෙසක්|ඇසළ|බිනර|වප්|ඉල්|උඳුවප්", ..NONE },
    Language { code: "he", months: "ינואר|פברואר|מרץ|אפריל|מאי|יוני|יולי|אוגוסט|ספטמבר|אוקטובר|נובמבר|דצמבר|ינו׳|פבר׳|אפר׳|אוג׳|ספט׳|אוק׳|נוב׳|דצמ׳", addresses: r#"(?:רחוב|רח'|שד'|שדרות)(?: [\p{Hebrew}"']{1,20}){1,4} \d{1,4}"#, ..NONE },
    Language { code: "ar", months: "يناير|فبراير|مارس|أبريل|مايو|يونيو|يوليو|أغسطس|سبتمبر|أكتوبر|نوفمبر|ديسمبر", addresses: r#"(?:\d{1,4} )?(?:شارع|طريق)(?: \p{Arabic}{1,20}){1,4}(?:،? \d{1,4})?"#, ..NONE },
    Language { code: "af", months: "januarie|februarie|maart|april|mei|junie|julie|augustus|september|oktober|november|desember|jan|feb|mrt|apr|jun|jul|aug|sep|okt|nov|des", ends: "straat|laan|singel", capital_ends: "weg|rylaan|plein", last: "straat|laan|rylaan", ..NONE },
    Language { code: "sw", months: "januari|februari|machi|aprili|mei|juni|julai|agosti|septemba|oktoba|novemba|desemba|jan|feb|mac|apr|jun|jul|ago|sep|okt|nov|des", ..NONE },
];
