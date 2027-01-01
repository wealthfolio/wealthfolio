//! The payee the app proposes for a transaction's bank text. Only the user
//! creates it: automatic passes never name a payee from a description or a
//! note.

use wealthfolio_core::activities::MAX_PAYEE_NAME_CHARS;

use super::{brands, is_separator, normalize_payee_name};

/// A name is proposed for a group of at least this many transactions. Texts
/// seen once are left to the user.
pub const MIN_SUGGESTED_TRANSACTIONS: usize = 2;

/// Payment services whose text names the merchant after them, with or
/// without a `*`, as in `SQ *MORNING OWL` or `SP LAKE SHOP`. Without a
/// merchant there, the text names no payee.
const AGGREGATORS: &[&str] = &[
    "paypal", "pp", "sq", "squ", "sp", "tst", "iz", "sumup", "zettle", "google", "py", "fs", "par",
];

/// Words that say how a card was used rather than who was paid.
const NOISE: &[&str] = &[
    "store", "pos", "purchase", "debit", "credit", "card", "visa", "mc", "ach",
];

/// Words that say what kind of movement it was. A text made of only these
/// names no payee.
const GENERIC: &[&str] = &[
    "transfer",
    "transferred",
    "e-transfer",
    "etransfer",
    "interac",
    "atm",
    "withdrawal",
    "deposit",
    "cheque",
    "check",
    "payment",
    "fee",
    "fees",
    "monthly",
    "annual",
    "yearly",
    "interest",
    "refund",
    "paid",
    "received",
    "paypal",
    "online",
    "mobile",
    "bank",
    "banking",
    "bill",
    "service",
    "charge",
    "from",
    "to",
    "xfer",
    "inst",
    "instant",
    "autopay",
    "electronic",
    "maintenance",
    "rebate",
    "waived",
    "dispute",
    "statement",
    "cashback",
    // Spanish, as banks write them with or without accents.
    "retirada",
    "efectivo",
    "cajero",
    "disposicion",
    "disposición",
    "reintegro",
    "ret",
    "comision",
    "comisión",
    "retrocesion",
    "retrocesión",
    "anulacion",
    "anulación",
    "retencion",
    "retención",
    "mantenimiento",
    "cuota",
    "prestamo",
    "préstamo",
    "transferencia",
    "inmediata",
    "enviada",
    "enviado",
    "recibida",
    "recibido",
    "traspaso",
    "adeudo",
    "recibo",
    "bizum",
    "favor",
    // Other European banks' transfers and direct debits.
    "virement",
    "überweisung",
    "ueberweisung",
    "lastschrift",
    "bonifico",
    "overboeking",
    "prelevement",
    "prélèvement",
    // Card payments, with the card's number or a date after them.
    "compra",
    "pago",
    "tarjeta",
    "tarj",
    "paiement",
    "achat",
    "facture",
    "carte",
    "cb",
    "cartao",
    "cartão",
    "pagamento",
    "carta",
    "kartenzahlung",
    "credito",
    "crédito",
    "debito",
    "débito",
    "bancaire",
    "bleue",
    "debitkarte",
    "kreditkarte",
    "girocard",
];

/// Words that join [`GENERIC`] words, as in `CUOTA DE PRÉSTAMO` or
/// `TRANSFERENCIA A ANA`. They are left out only after one: `DE BIJENKORF`
/// is a name.
const CONNECTORS: &[&str] = &["de", "a", "en"];

/// Words that join a [`GENERIC`] word only to another bank word or to a number,
/// as in `PAGO CON VISA` or `CARTE DU 121126`. Before any other word they start
/// a name, as in `PAYMENT TO CON EDISON`.
const INNER_CONNECTORS: &[&str] = &["con", "par", "du", "di"];

/// Spanish bank terms that also start merchants' names, as in
/// `SERVICIOS PETROLIFEROS` or `RETRO FITNESS`, and the words that join them.
/// They are never left out of a name: only a text with no other words than
/// these and [`GENERIC`] ones names no payee.
const AMBIGUOUS_TERMS: &[&str] = &[
    "comisiones",
    "servicios",
    "administracion",
    "administración",
    "gastos",
    "valores",
    "tarjeta",
    "tarj",
    "t",
    "mensual",
    "emision",
    "emisión",
    "mant",
    "depositos",
    "depósitos",
    "fraccionamiento",
    "rendimientos",
    "capital",
    "credito",
    "crédito",
    "com",
    "retro",
    "a",
    "de",
    "y",
    "en",
    "con",
    "por",
];

/// Words of [`GENERIC`] that say money was moved rather than spent.
const TRANSFER_WORDS: &[&str] = &[
    "transfer",
    "transferred",
    "e-transfer",
    "etransfer",
    "xfer",
    "transferencia",
    "traspaso",
    "bizum",
    "virement",
    "überweisung",
    "ueberweisung",
    "bonifico",
    "overboeking",
];

/// Words of [`GENERIC`] that say cash was taken from a machine: what follows
/// is where the machine is, not who was paid.
const CASH_MACHINE: &[&str] = &["atm", "efectivo", "cajero"];

/// US states and Canadian provinces, as card texts end: `… SPRINGFIELD IL`.
/// `CO` is left out: it more often ends a company's name.
const REGIONS: &[&str] = &[
    "al", "ak", "az", "ar", "ca", "ct", "de", "dc", "fl", "ga", "hi", "id", "il", "in", "ia", "ks",
    "ky", "la", "me", "md", "ma", "mi", "mn", "ms", "mo", "mt", "ne", "nv", "nh", "nj", "nm", "ny",
    "nc", "nd", "oh", "ok", "or", "pa", "ri", "sc", "sd", "tn", "tx", "ut", "vt", "va", "wa", "wv",
    "wi", "wy", "ab", "bc", "mb", "nb", "nl", "ns", "nt", "nu", "on", "pe", "qc", "sk", "yt",
];

/// At most this many leading words of a text are looked up as a brand.
const MAX_BRAND_WORDS: usize = 4;

/// The text a transaction's payee is proposed from: the name its source gave,
/// else its description, else its note.
pub fn bank_text<'a>(
    imported_name: Option<&'a str>,
    description: Option<&'a str>,
    notes: Option<&'a str>,
) -> Option<&'a str> {
    [imported_name, description, notes]
        .into_iter()
        .flatten()
        .find(|text| !text.trim().is_empty())
}

/// The payee name proposed for a bank text: a bundled brand when the text
/// starts with one, else the merchant's words, in title case.
///
/// The merchant ends at the first store number, phone number or web address,
/// and a trailing state or province is left out, so
/// `BURGER BARN 0042 SPRINGFIELD IL` is `Burger Barn` and `ACME COFFEE TX` is
/// `Acme Coffee`. A city with no number before it stays in the name: it
/// cannot be told from the merchant's own last word, and dropping that word
/// would make one payee of two merchants. Leading words that only say what kind of movement it
/// was are left out, so `ONLINE BILL PAYMENT HYDRO` is `Hydro`, and so is a
/// payment service's name before the merchant's. None when the text names no
/// payee: only such words or a place, a cash machine, an aggregator alone, or
/// a name too long to be one.
pub fn suggested_payee_name(text: &str) -> Option<String> {
    suggested_payee(text).map(|payee| payee.name)
}

/// A payee proposed for a bank text, as [`suggested_payee_name`] names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedPayee {
    pub name: String,
    /// What groups the transactions it is proposed for: every word of the
    /// merchant as names are compared, also those the name leaves out, so
    /// `Joe's Diner` and `JOES DINER` are one, and `North County Animal
    /// Hospital` and `North County Animal Pharmacy` are two.
    pub key: String,
    /// The words of the text the name comes from, as names are compared:
    /// `amzn mktp` for Amazon.
    pub(super) words: String,
}

impl SuggestedPayee {
    fn brand((brand, words): (&brands::Brand, String)) -> Self {
        Self {
            name: brand.name.clone(),
            key: normalize_payee_name(&brand.name),
            words: normalize_payee_name(&words),
        }
    }
}

/// The payee [`suggested_payee_name`] proposes, with its grouping key.
pub fn suggested_payee(text: &str) -> Option<SuggestedPayee> {
    // A note's tail after ` · ` and anything from a bracket on are the
    // user's or the app's words, not the merchant's, once a merchant was
    // named before them. A bracket before the merchant, as the phone number
    // in `SQ *(555) PIZZA`, is left out on its own.
    let mut rest = text.split(" · ").next().unwrap_or_default();
    let mut kept = String::new();
    while let Some(at) = rest.find(['(', '[']) {
        kept.push_str(&rest[..at]);
        if names_something(&rest[..at]) {
            if let Some(payee) = payee_named(&kept) {
                return Some(payee);
            }
        }
        kept.push(' ');
        rest = after_bracket(&rest[at..]);
    }
    kept.push_str(rest);
    payee_named(&kept)
}

/// What follows the bracketed part this text starts with: nothing when it is
/// never closed.
fn after_bracket(text: &str) -> &str {
    text.find([')', ']']).map_or("", |close| &text[close + 1..])
}

/// [`suggested_payee`] for a text without a note or brackets.
fn payee_named(text: &str) -> Option<SuggestedPayee> {
    let text = text.to_lowercase();
    let raw: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '*' || c == '#')
        .flat_map(split_glued_number)
        .filter(|word| !word.is_empty())
        .collect();
    // Leading words such as `POS` or `PAYMENT` go first, so the aggregator or
    // brand after them is found as it is written.
    let start = raw
        .iter()
        .enumerate()
        .position(|(at, word)| {
            let word = clean(word);
            !NOISE.contains(&word)
                && !GENERIC.contains(&word)
                && !(is_connector(word, raw.get(at + 1))
                    && at
                        .checked_sub(1)
                        .is_some_and(|before| GENERIC.contains(&clean(raw[before]))))
        })
        .unwrap_or(raw.len());
    // What follows `ATM` is where the machine is, not who was paid.
    if raw[..start]
        .iter()
        .any(|word| CASH_MACHINE.contains(&clean(word)))
    {
        return None;
    }
    // Whether the leading words end with a bank term, which a connector after
    // a reference, as in `TRANSFERENCIA 0042 A ANA`, still joins.
    let mut after_generic = start
        .checked_sub(1)
        .is_some_and(|before| GENERIC.contains(&clean(raw[before])));
    let mut raw = &raw[start..];
    if raw.len() > 1 && is_aggregator(&text, clean(raw[0])) {
        raw = &raw[1..];
        after_generic = false;
    }
    // A brand whose name has digits or signs, such as `Microsoft 365` or
    // `Disney+`, is matched before the words are cleaned.
    if let Some(brand) = leading_brand(raw) {
        return Some(SuggestedPayee::brand(brand));
    }
    let mut words: Vec<&str> = Vec::new();
    // Whether every word kept so far is a bank term.
    let mut only_generic = true;
    for (at, word) in raw.iter().enumerate() {
        if is_reference(word) {
            if !only_generic {
                break;
            }
            // A store number or a transfer's reference before the merchant.
            continue;
        }
        let word = clean(word);
        let joined = words
            .last()
            .map_or(after_generic, |last| GENERIC.contains(last));
        if joined && only_generic && is_connector(word, raw.get(at + 1)) {
            continue;
        }
        if !word.is_empty() && !NOISE.contains(&word) {
            only_generic &= GENERIC.contains(&word);
            words.push(word);
        }
    }
    let start = words
        .iter()
        .position(|word| !GENERIC.contains(word) && names_something(word))?;
    let mut words = words.split_off(start);
    if words.last().is_some_and(|word| REGIONS.contains(word)) && words.len() > 1 {
        words.pop();
        // As in `DELTA DENTAL OF CA`: a name does not end with `of`.
        if words
            .last()
            .is_some_and(|word| ["of", "and", "&"].contains(word))
        {
            words.pop();
        }
    }
    if let Some(brand) = leading_brand(&words) {
        return Some(SuggestedPayee::brand(brand));
    }
    if words.iter().all(|word| {
        AGGREGATORS.contains(word)
            || GENERIC.contains(word)
            || AMBIGUOUS_TERMS.contains(word)
            || REGIONS.contains(word)
            || !names_something(word)
    }) {
        return None;
    }
    let name = words
        .iter()
        .map(|word| display_word(word))
        .collect::<Vec<_>>()
        .join(" ");
    let key = normalize_payee_name(&words.join(" "));
    (name.chars().count() <= MAX_PAYEE_NAME_CHARS).then(|| SuggestedPayee {
        name,
        words: key.clone(),
        key,
    })
}

/// Whether a bank text starts by saying money was moved, as
/// `TRANSFERRED TO SAVINGS` or `E-TRANSFER ROSS SMITH` do: what it names may
/// be one of the user's own accounts.
pub fn is_transfer_text(text: &str) -> bool {
    // Brackets hold the bank's or the app's details, as `[card 4021]`.
    let mut rest = text;
    let mut text = String::new();
    while let Some(at) = rest.find(['(', '[']) {
        text.push_str(&rest[..at]);
        text.push(' ');
        rest = after_bracket(&rest[at..]);
    }
    text.push_str(rest);
    let text = text.to_lowercase();
    // A reference among the leading words is skipped, as a payee's name
    // skips it.
    text.split(|c: char| c.is_whitespace() || c == '*' || c == '#')
        .filter(|word| !clean(word).is_empty())
        .take_while(|word| {
            let clean = clean(word);
            NOISE.contains(&clean) || GENERIC.contains(&clean) || is_reference(word)
        })
        .any(|word| TRANSFER_WORDS.contains(&clean(word)))
}

/// Whether a word after a bank term only joins it to the next word.
fn is_connector(word: &str, next: Option<&&str>) -> bool {
    CONNECTORS.contains(&word)
        || (INNER_CONNECTORS.contains(&word)
            && next.is_some_and(|next| {
                let word = clean(next);
                is_reference(next) || GENERIC.contains(&word) || NOISE.contains(&word)
            }))
}

/// The brand the longest run of leading words names, and those words.
fn leading_brand(words: &[&str]) -> Option<(&'static brands::Brand, String)> {
    (1..=words.len().min(MAX_BRAND_WORDS))
        .rev()
        .map(|count| words[..count].join(" "))
        .find_map(|words| brands::match_name(&words).map(|brand| (brand, words)))
}

/// Whether a leading word is a payment service before the merchant: a short
/// processor code such as `SQ` always, a name such as `GOOGLE` only before a
/// `*`, with or without spaces before it, as it may be the payee itself.
fn is_aggregator(text: &str, word: &str) -> bool {
    AGGREGATORS.contains(&word)
        && (word.chars().count() <= 3
            || text
                .match_indices(word)
                .any(|(at, _)| text[at + word.len()..].trim_start().starts_with('*')))
}

/// A word without the punctuation around it, as names are compared: `&`,
/// `+` and marks stay, so `OAK & ASH` is not `OAK ASH`.
fn clean(word: &str) -> &str {
    word.trim_matches(is_separator)
}

/// Whether a word has a letter or a digit: `&` alone names no one.
fn names_something(word: &str) -> bool {
    word.chars().any(char::is_alphanumeric)
}

/// A store or phone number, an order reference or a web address: what ends
/// a merchant's name. A word with more letters than digits, such as
/// `7-ELEVEN`, is a name.
fn is_reference(word: &str) -> bool {
    let digits = word.chars().filter(|c| c.is_numeric()).count();
    (digits > 0 && digits >= word.chars().filter(|c| c.is_alphabetic()).count())
        || word.contains('/')
        || word.starts_with("www.")
        || word.starts_with("http")
        || is_masked_number(word)
}

/// A card number with digits hidden, as `4021XXXXXXXX1234`, `X1234` or `XXXX`.
/// `X` alone is a name.
fn is_masked_number(word: &str) -> bool {
    let word = clean(word);
    word.len() > 1 && word.chars().all(|c| c == 'x' || c.is_ascii_digit())
}

/// The parts of a word where a number of three or more digits meets letters,
/// as a fixed-width bank field glues them: `0123SPRINGFIELD`.
fn split_glued_number(word: &str) -> Vec<&str> {
    if is_masked_number(word) {
        return vec![word];
    }
    let mut runs: Vec<(bool, usize, usize)> = Vec::new();
    for (at, c) in word.char_indices() {
        let numeric = c.is_numeric();
        let end = at + c.len_utf8();
        match runs.last_mut() {
            Some((kind, _, run_end)) if *kind == numeric => *run_end = end,
            _ => runs.push((numeric, at, end)),
        }
    }
    let long_number = |&(numeric, start, end): &(bool, usize, usize)| {
        numeric && word[start..end].chars().count() >= 3
    };
    let mut parts = Vec::new();
    let mut start = 0;
    for pair in runs.windows(2) {
        if long_number(&pair[0]) || long_number(&pair[1]) {
            parts.push(&word[start..pair[1].1]);
            start = pair[1].1;
        }
    }
    parts.push(&word[start..]);
    parts
}

/// A word of a proposed name: in title case, but a short acronym such as
/// `CVS` or `AB&C` stays in capitals.
fn display_word(word: &str) -> String {
    let count = word.chars().count();
    let acronym = (word.contains('&') && count <= 5)
        || ((3..=4).contains(&count)
            && word.chars().all(|c| c.is_ascii_alphabetic())
            && !word.chars().any(|c| "aeiouy".contains(c)));
    if acronym {
        word.to_uppercase()
    } else {
        title_case(word)
    }
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_cleaned_from_the_bank_text() {
        for (text, name) in [
            ("STARBUCKS STORE 04287", Some("Starbucks")),
            ("STARBUCKS 1123 TORONTO ON", Some("Starbucks")),
            ("AMAZON.COM*A1B2C3", Some("Amazon")),
            ("POS PURCHASE JOES CAFE #12 TORONTO ON", Some("Joes Cafe")),
            ("COBS BREAD", Some("Cobs Bread")),
            ("Café Nero 0045", Some("Café Nero")),
            ("MICROSOFT 365 MSBILL.INFO", Some("Microsoft 365")),
            ("DISNEY+ 8885", Some("Disney+")),
            ("PAYMENT MICROSOFT 365", Some("Microsoft 365")),
            ("POS GOOGLE *SPOTIFY", Some("Spotify")),
            ("POS SQ *MORNING OWL", Some("Morning Owl")),
            ("ATM WITHDRAWAL ١٢٣٤", None),
            ("ＳＨＯＰ １２３", Some("Ｓｈｏｐ")),
            ("1234 5678", None),
            ("", None),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn a_brand_is_named_as_banks_write_it() {
        for (text, name) in [
            ("AMZN MKTP US*2K4AB1", "Amazon"),
            ("WM SUPERCENTER #1234 AUSTIN TX", "Walmart"),
            ("WAL-MART #0512", "Walmart"),
            ("TESCO STORES 6521", "Tesco"),
            ("APPLE.COM/BILL ICLOUD", "Apple"),
            ("ITUNES.COM/BILL 866-712-7753", "Apple"),
            ("SOUTHWES 5262345678", "Southwest Airlines"),
            ("MICROSOFT*XBOX", "Xbox"),
            ("DELTA AIR LINES 0062", "Delta Air Lines"),
            // A word that also leads other payees' text is no brand alone.
            ("ROGERS CENTRE CONCESSIONS", "Rogers Centre Concessions"),
            ("ROGERS WIRELESS 0412", "Rogers Wireless"),
            ("PUMA ENERGY #123", "Puma Energy"),
            ("TELEKOM DEUTSCHLAND GMBH 0815", "Telekom Deutschland"),
            ("TELEKOM SLOVENIJE, D.D.", "Telekom Slovenije D.d"),
            ("INTACT DENTAL CLINIC", "Intact Dental Clinic"),
            ("DELTA DENTAL OF CA", "Delta Dental"),
            ("E-TRANSFER ROSS SMITH", "Ross Smith"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
    }

    /// A note's tail after ` · ` and anything from a bracket on are not the
    /// merchant's name.
    #[test]
    fn a_note_tail_or_a_bracket_is_left_out() {
        for (text, name) in [
            ("BEAN CAFE · TRN-3f2a", Some("Bean Cafe")),
            ("Lunch with Sam · TRN-3f2a", Some("Lunch With Sam")),
            (
                "BEAN CAFE (moved between my own accounts)",
                Some("Bean Cafe"),
            ),
            ("(moved between my own accounts)", None),
            ("BEAN CAFE [card 4021]", Some("Bean Cafe")),
            ("BEAN CAFE [card 4021] (refunded)", Some("Bean Cafe")),
            // A bracket before the merchant is not the end of its name.
            ("SQ *(555) PIZZA", Some("Pizza")),
            ("[card 4021] BEAN CAFE (refunded)", Some("Bean Cafe")),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
        // However many there are, one at a time.
        let many = format!("{}BEAN CAFE", "[ref 1] ".repeat(50_000));
        assert_eq!(suggested_payee_name(&many).as_deref(), Some("Bean Cafe"));
    }

    #[test]
    fn a_name_too_long_for_a_payee_is_not_proposed() {
        let word = "a".repeat(MAX_PAYEE_NAME_CHARS);
        assert_eq!(
            suggested_payee_name(&word).as_deref(),
            Some(title_case(&word).as_str())
        );
        assert_eq!(suggested_payee_name(&format!("{word} b")), None);
    }

    #[test]
    fn store_numbers_fold_into_one_key() {
        let key = |text| suggested_payee(text).unwrap().key;
        assert_eq!(
            key("STARBUCKS STORE 04287"),
            key("STARBUCKS 1123 TORONTO ON")
        );
        assert_eq!(key("COBS BREAD #12"), key("COBS BREAD 0099"));
        assert_ne!(key("COBS BREAD"), key("COBS CAFE"));
        assert_ne!(key("NEW YORK TIMES 0042"), key("NEW YORK LIFE INS"));
        assert_ne!(key("ST MARYS HOSPITAL"), key("ST MARYS PHARMACY"));
        assert_eq!(key("ST MARY'S HOSPITAL 0042"), key("ST MARYS HOSPITAL"));
        assert_ne!(key("OAK AND ASH 0042"), key("OAK ASH 0043"));
        // The name shows three words; the key keeps them all.
        assert_ne!(
            key("NORTH COUNTY ANIMAL HOSPITAL #12"),
            key("NORTH COUNTY ANIMAL PHARMACY #34")
        );
        // `&`, `+` and a mark written apart are part of the name.
        assert_ne!(key("OAK & ASH #12"), key("OAK ASH #34"));
        assert_ne!(
            key("\u{304b}\u{304d}\u{3099} #12"),
            key("\u{304b}\u{304d} #34")
        );
        assert_eq!(
            suggested_payee_name("OAK & ASH #12").as_deref(),
            Some("Oak & Ash")
        );
    }

    #[test]
    fn an_aggregator_is_named_by_its_merchant_or_not_at_all() {
        for (text, name) in [
            ("SQ *MORNING OWL TORONTO #5523", Some("Morning Owl Toronto")),
            ("PAYPAL *SPOTIFY 4029357733", Some("Spotify")),
            ("GOOGLE *YouTube", Some("Youtube")),
            ("GOOGLE  *YOUTUBE", Some("Youtube")),
            ("GOOGLE\t*YOUTUBE", Some("Youtube")),
            ("PAYPAL \t *SPOTIFY", Some("Spotify")),
            ("PAYPAL *", None),
            ("PAYPAL *12345", None),
            ("PAYPAL TRANSFER", None),
            ("SQ * 0042", None),
            ("SQ", None),
            ("SQ 0042", None),
            // A processor's code leads the merchant without a `*` too.
            ("SQ COFFEE HUT 0042", Some("Coffee Hut")),
            ("SP LAKE SHOP", Some("Lake Shop")),
            ("PAR*TACO HUT", Some("Taco Hut")),
            ("PY SCHOOL DISTRICT", Some("School District")),
            ("FS *GAMEXSTORE 855-555-0100", Some("Gamexstore")),
            // A service's name does only before a `*`, so this is Google's.
            ("GOOGLE CLOUD", Some("Google")),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn a_name_ends_at_a_number_or_address_and_leaves_the_place_out() {
        for (text, name) in [
            ("BURGER BARN 0042 SPRINGFIELD IL", Some("Burger Barn")),
            // Only the state goes: a city is told from the merchant's own
            // last word only after a number.
            (
                "BURGER BARN SHELBYVILLE IL",
                Some("Burger Barn Shelbyville"),
            ),
            (
                "0063 BURGER BARN SHELBYVILLE IL",
                Some("Burger Barn Shelbyville"),
            ),
            ("ACME COFFEE TX", Some("Acme Coffee")),
            ("ACME BOOKS TX", Some("Acme Books")),
            ("DINE IN", Some("Dine")),
            ("PIZZA PIE HTTPS://IPCHAIL", Some("Pizza Pie")),
            ("PIZZA PIE WWW.PIZZAPIE.COM", Some("Pizza Pie")),
            ("BIGBOXCOM#123 ANYTOWN MN", Some("Bigboxcom")),
            // A number glued to a city is cut from it.
            ("EXAMPLE AIR 0123456789SEATTLE WA", Some("Example Air")),
            ("7-ELEVEN 0042", Some("7-eleven")),
            ("HARBOR GRILL #0123", Some("Harbor Grill")),
            ("SPRINGFIELD IL", Some("Springfield")),
            // A cash machine's place names no payee.
            ("ATM# 0123 W MAIN SPRINGFIELD IL", None),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn apostrophes_and_short_acronyms_are_kept_as_written() {
        for (text, name) in [
            ("JOE'S DINER", "Joe's Diner"),
            ("AB&C MARKET 0042", "AB&C Market"),
            ("PDQ CAFE", "PDQ Cafe"),
            ("BBQ PIT", "BBQ Pit"),
            ("THE GYM", "The Gym"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
        let key = |text| suggested_payee(text).unwrap().key;
        assert_eq!(key("JOE'S DINER"), key("JOES DINER 0042"));
        assert_eq!(key("JOE\u{2019}S DINER"), key("JOES DINER"));
    }

    #[test]
    fn a_text_of_only_bank_words_names_no_payee() {
        for text in [
            "FEE WAIVED",
            "MAINTENANCE FEE WAIVED",
            "REBATE",
            "STATEMENT CREDIT",
            "INST XFER",
            "AUTOPAY PAYMENT",
        ] {
            assert_eq!(suggested_payee_name(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_text_that_only_says_what_kind_of_movement_names_no_payee() {
        for text in [
            "E-TRANSFER 0123",
            "INTERAC E-TRANSFER",
            "ATM WITHDRAWAL 4411",
            "Online banking transfer",
            "MONTHLY FEE",
            "INTEREST PAID",
            "ANNUAL FEE 2026",
        ] {
            assert_eq!(suggested_payee_name(text), None, "{text:?}");
        }
        // The words after them name someone, and keep payees apart.
        for (text, name) in [
            ("ONLINE BILL PAYMENT HYDRO", "Hydro"),
            ("ONLINE BILL PAYMENT TELCO", "Telco"),
            ("PAYMENT NETFLIX.COM", "Netflix"),
            // A reference before the name is skipped, as a store number is.
            ("INTERAC E-TRANSFER 123456 ROSS SMITH", "Ross Smith"),
            ("TRANSFERRED TO ROSS SMITH", "Ross Smith"),
            ("BILL PAYMENT 0042 HYDRO ONE", "Hydro One"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_text_that_starts_with_a_transfer_says_so() {
        for text in [
            "TRANSFERRED TO SAVINGS 1234",
            "Online Transfer to CHK ...0042",
            "INTERAC E-TRANSFER 123456 ROSS SMITH",
            "POS XFER *JOHN",
            "[card 4021] TRANSFERRED TO SAVINGS",
            "ONLINE #0042 TRANSFER TO SAVINGS",
        ] {
            assert!(is_transfer_text(text), "{text:?}");
        }
        for text in [
            "ONLINE BILL PAYMENT HYDRO",
            "TRANSFERWISE",
            "COFFEE TRANSFER CO",
            "",
        ] {
            assert!(!is_transfer_text(text), "{text:?}");
        }
    }

    /// Spanish bank texts shaped like a tester's (PR #2788): a cash
    /// withdrawal, a fee, a loan instalment or a transfer is no merchant.
    #[test]
    fn spanish_bank_terms_name_no_payee() {
        for text in [
            "Retirada De Efectivo Con Tarjeta Villanueva Del Rio",
            "RETIRADA DE EFECTIVO CAJERO 4411 VILLANUEVA",
            "Comisión De Mantenimiento",
            "COMISION DE MANTENIMIENTO",
            "Cuota De Préstamo",
            "CUOTA DE PRESTAMO 0042",
            "Transferencia Inmediata Enviada",
            "TRASPASO",
            "Adeudo",
            "Recibo",
            "Bizum",
            "DISPOSICION DE EFECTIVO EN CAJERO",
            "RET. EFECTIVO A DEBITO CON TARJ. EN CAJERO. AUT.",
            "CUOTA MENSUAL DE FRACCIONAMIENTO DE GASTOS",
            "ADEUDO MENSUAL DE TARJETA",
            "COMISIONES Y GASTOS",
            "COMISIONES Y GASTOS A TARJETA",
            "COM. EMISION TARJ.",
            "ANULACIÓN COMISIÓN DE TARJETA",
            "RETRO COMISION DE MANTENIMIENTO",
            "COM. EMISION Y MANT T. CREDITO",
            "VALORES - ADMINISTRACION DE DEPOSITOS",
            "RETENCION RENDIMIENTOS CAPITAL",
        ] {
            assert_eq!(suggested_payee_name(text), None, "{text:?}");
        }
        // The words after them name someone, and a name may start with a
        // word that only joins them.
        for (text, name) in [
            ("TRANSFERENCIA A FAVOR DE JUAN PEREZ", "Juan Perez"),
            ("DE BIJENKORF", "De Bijenkorf"),
            ("A LA CARTE 1234", "A La Carte"),
            ("POS DE BIJENKORF", "De Bijenkorf"),
            ("DEBIT A LA CARTE 1234", "A La Carte"),
            ("ADEUDO RECIBO AGUAS DEL VALLE", "Aguas Del Valle"),
            ("RECIBO GIMNASIO SOL", "Gimnasio Sol"),
            ("BIZUM ENVIADO A ANA RUIZ", "Ana Ruiz"),
            ("Transferencia Inmediata Enviada A Ana Ruiz", "Ana Ruiz"),
            ("TRANSFERENCIA 123456 A ANA RUIZ", "Ana Ruiz"),
            ("TRANSFERENCIA 0042 INMEDIATA A ANA RUIZ", "Ana Ruiz"),
            ("MERCADONA 123 DE SEVILLA", "Mercadona"),
            ("POS 1234 DE BIJENKORF", "De Bijenkorf"),
            ("SERVICIOS PETROLIFEROS", "Servicios Petroliferos"),
            (
                "RECIBO ADMINISTRACION DE LOTERIAS",
                "Administracion De Loterias",
            ),
            ("RETRO FITNESS", "Retro Fitness"),
            ("COMISIONES OBRERAS", "Comisiones Obreras"),
            ("PAYMENT CON EDISON", "Con Edison"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
    }

    /// The words for a card payment and the card's number come before the
    /// merchant. Taken as its name, they would be on nearly every row.
    #[test]
    fn card_payment_words_and_masked_numbers_are_left_out() {
        for (text, name) in [
            (
                "COMPRA TARJ. 4021XXXXXXXX1234 MERCADONA VALENCIA",
                Some("Mercadona Valencia"),
            ),
            ("COMPRA CON TARJETA 1234 EN BAR SOL", Some("Bar Sol")),
            (
                "CARTE 12/11/26 BOULANGERIE PAUL CB*4021",
                Some("Boulangerie Paul Cb"),
            ),
            ("PAIEMENT PAR CARTE X1234 LE FOURNIL", Some("Le Fournil")),
            ("FACTURE CARTE DU 121126 LE FOURNIL", Some("Le Fournil")),
            ("COMPRA CARTAO 1234 PADARIA SOL", Some("Padaria Sol")),
            ("PAGAMENTO CARTA 1234 BAR ROMA", Some("Bar Roma")),
            ("KARTENZAHLUNG 1234 CAFE MITTE", Some("Cafe Mitte")),
            ("VISA XXXX XXXX XXXX 1234 BEAN CAFE", Some("Bean Cafe")),
            ("BEAN CAFE XXXXXXXXXXXX1234", Some("Bean Cafe")),
            ("COMPRA TARJETA CREDITO 1234 BAR SOL", Some("Bar Sol")),
            (
                "COMPRA CON TARJETA DE CRÉDITO 1234 BAR SOL",
                Some("Bar Sol"),
            ),
            ("PAGO CON VISA 1234 BAR SOL", Some("Bar Sol")),
            ("PAIEMENT PAR VISA 1234 LE FOURNIL", Some("Le Fournil")),
            ("COMPRA CARTAO DEBITO 1234 PADARIA SOL", Some("Padaria Sol")),
            ("PAGAMENTO CARTA DI DEBITO 1234 BAR ROMA", Some("Bar Roma")),
            ("CARTE BANCAIRE 1234 LE FOURNIL", Some("Le Fournil")),
            ("CARTE BLEUE 1234 LE FOURNIL", Some("Le Fournil")),
            ("GIROCARD 1234 CAFE MITTE", Some("Cafe Mitte")),
            ("COMPRA TARJ. 4021XXXXXXXX1234", None),
            ("PAIEMENT CB", None),
            // A joining word starts a name when no bank word follows it.
            ("PAYMENT TO CON EDISON", Some("Con Edison")),
            ("BILL PAYMENT CON ED", Some("Con Edison")),
            ("PAGAMENTO DI MARCO PIZZA", Some("Di Marco Pizza")),
            // Words of a name stay where they do not lead.
            ("A LA CARTE 1234", Some("A La Carte")),
            ("X CORP", Some("X Corp")),
            ("XXL SPORT 0042", Some("XXL Sport")),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    /// A transfer is flagged, so the suggestion is not ticked by default.
    #[test]
    fn spanish_and_european_transfer_texts_say_so() {
        for text in [
            "Transferencia Inmediata Enviada A Ana Ruiz",
            "TRASPASO A CUENTA AHORRO",
            "BIZUM ENVIADO A ANA RUIZ",
            "VIREMENT SEPA RECU MARIE DUPONT",
            "UEBERWEISUNG MAX MUSTER",
            "BONIFICO A MARIO ROSSI",
            "OVERBOEKING NAAR J JANSEN",
        ] {
            assert!(is_transfer_text(text), "{text:?}");
        }
        for text in ["ADEUDO RECIBO AGUAS DEL VALLE", "COMISION DE MANTENIMIENTO"] {
            assert!(!is_transfer_text(text), "{text:?}");
        }
    }

    #[test]
    fn the_text_comes_from_the_import_then_the_description_then_the_note() {
        assert_eq!(bank_text(Some("A"), Some("B"), Some("C")), Some("A"));
        assert_eq!(bank_text(Some(" "), Some("B"), Some("C")), Some("B"));
        assert_eq!(bank_text(None, None, Some("C")), Some("C"));
        assert_eq!(bank_text(None, Some(""), None), None);
    }

    /// US card texts shaped like those of a tester's bank export (PR #2788),
    /// each with the merchant a person would file it under, or none for a
    /// movement that names no merchant.
    const US_CARD_TEXTS: &[(&str, Option<&str>)] = &[
        ("BURGER BARN 0042 SPRINGFIELD IL", Some("burger barn")),
        ("BURGER BARN 0117 SHELBYVILLE IL", Some("burger barn")),
        ("BURGER BARN 0300 CAPITAL CITY", Some("burger barn")),
        ("0063 BURGER BARN SHELBYVILLE IL", Some("burger barn")),
        ("BURGER BARN #19 SHELBYVILLE IL", Some("burger barn")),
        ("JOES DINER SPRINGFIELD IL", Some("joes diner")),
        ("JOES DINER 0042 SHELBYVILLE IL", Some("joes diner")),
        ("JOE'S DINER SPRINGFIELD IL", Some("joes diner")),
        ("JOE\u{2019}S DINER 5555 SPRINGFIELD IL", Some("joes diner")),
        ("SQ *COFFEE HUT #123 SPRINGFIELD IL", Some("coffee hut")),
        ("SQ *COFFEE HUT #124 SPRINGFIELD IL", Some("coffee hut")),
        ("SQ COFFEE HUT 0042", Some("coffee hut")),
        ("SP LAKE SHOP", Some("lake shop")),
        ("SP LAKE SHOP 0012", Some("lake shop")),
        ("PET PALACE SPRINGFIELD IL", Some("pet palace")),
        ("PET PALACE 0099 SHELBYVILLE IL", Some("pet palace")),
        ("ACME CAFE 0042 SPRINGFIELD IL", Some("acme cafe")),
        ("ACME CAFE 0043 SHELBYVILLE IL", Some("acme cafe")),
        ("EXAMPLE AIR 0123456789SEATTLE WA", Some("example air")),
        (
            "EXAMPLE AIR 0123456789012SPRINGFIELD WA",
            Some("example air"),
        ),
        ("BIGBOXCOM#123 ANYTOWN MN", Some("bigboxcom")),
        ("BIGBOXCOM#456 SPRINGFIELD MN", Some("bigboxcom")),
        ("PAR*TACO HUT", Some("taco hut")),
        ("PAR*TACO HUT 0042", Some("taco hut")),
        ("PY SCHOOL DISTRICT", Some("school district")),
        ("PY *SCHOOL DISTRICT 12", Some("school district")),
        ("FS *GAMEXSTORE", Some("gamexstore")),
        ("FS *GAMEXSTORE 855-555-0100", Some("gamexstore")),
        ("PIZZA PIE HTTPS://IPCHAIL", Some("pizza pie")),
        ("PIZZA PIE 0042 SPRINGFIELD IL", Some("pizza pie")),
        ("MAMA ROSA'S SPRINGFIELD IL", Some("mama rosas")),
        ("MAMA ROSAS 0042 SPRINGFIELD IL", Some("mama rosas")),
        ("AB&C MARKET 0042 SPRINGFIELD IL", Some("ab&c market")),
        ("AB&C MARKET 0043 SHELBYVILLE IL", Some("ab&c market")),
        ("NEW YORK TIMES 0042", Some("new york times")),
        ("NEW YORK TIMES 0117 NEW YORK NY", Some("new york times")),
        ("NEW YORK LIFE INS", Some("new york life")),
        ("NEW YORK LIFE INS 0042", Some("new york life")),
        ("ST MARYS HOSPITAL", Some("st marys hospital")),
        ("ST MARY'S HOSPITAL 0042", Some("st marys hospital")),
        (
            "ST MARYS PHARMACY 0042 SPRINGFIELD IL",
            Some("st marys pharmacy"),
        ),
        ("ST MARYS PHARMACY", Some("st marys pharmacy")),
        ("ACME COFFEE TX", Some("acme coffee")),
        ("ACME COFFEE 0042 AUSTIN TX", Some("acme coffee")),
        ("ACME BOOKS TX", Some("acme books")),
        ("ACME BOOKS 0042 AUSTIN TX", Some("acme books")),
        ("OAK AND ASH 0042", Some("oak and ash")),
        ("OAK AND ASH 0043", Some("oak and ash")),
        ("OAK ASH 0042", Some("oak ash")),
        ("OAK ASH 0043", Some("oak ash")),
        (
            "NORTH COUNTY ANIMAL HOSPITAL #12",
            Some("north county animal hospital"),
        ),
        (
            "NORTH COUNTY ANIMAL HOSPITAL #13",
            Some("north county animal hospital"),
        ),
        (
            "NORTH COUNTY ANIMAL PHARMACY #34",
            Some("north county animal pharmacy"),
        ),
        (
            "NORTH COUNTY ANIMAL PHARMACY #35",
            Some("north county animal pharmacy"),
        ),
        ("ATM# 0123 W MAIN SPRINGFIELD IL", None),
        ("ATM# 0456 W MAIN SPRINGFIELD IL", None),
        ("FEE WAIVED", None),
        ("MAINTENANCE FEE WAIVED", None),
        ("MAINTENANCE FEE WAIVED", None),
        ("REBATE", None),
        ("REBATE", None),
        ("STATEMENT CREDIT", None),
        ("STATEMENT CREDIT", None),
        ("INST XFER", None),
        ("INST XFER", None),
        ("AUTOPAY PAYMENT", None),
        ("AUTOPAY PAYMENT", None),
    ];

    /// What suggestions make of the texts, as `suggestion_groups` in the
    /// cash activity service groups them.
    struct Grouping {
        /// Groups of at least [`MIN_SUGGESTED_TRANSACTIONS`] rows.
        groups: usize,
        /// Groups whose rows are no merchant.
        not_merchants: usize,
        /// Groups whose rows are more than one merchant.
        mixed: usize,
        /// Merchants whose rows are in more than one group, of any size.
        split: usize,
    }

    fn grouping(texts: &[(&str, Option<&str>)]) -> Grouping {
        use std::collections::{HashMap, HashSet};
        let mut groups: HashMap<String, Vec<Option<&str>>> = HashMap::new();
        for (text, merchant) in texts {
            if let Some(payee) = suggested_payee(text) {
                groups.entry(payee.key).or_default().push(*merchant);
            }
        }
        let mut keys_of: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (key, merchants) in &groups {
            for merchant in merchants.iter().flatten() {
                keys_of.entry(merchant).or_default().insert(key);
            }
        }
        let suggested: Vec<&Vec<Option<&str>>> = groups
            .values()
            .filter(|rows| rows.len() >= MIN_SUGGESTED_TRANSACTIONS)
            .collect();
        Grouping {
            groups: suggested.len(),
            not_merchants: suggested
                .iter()
                .filter(|rows| rows.iter().any(Option::is_none))
                .count(),
            mixed: suggested
                .iter()
                .filter(|rows| rows.iter().collect::<HashSet<_>>().len() > 1)
                .count(),
            split: keys_of.values().filter(|keys| keys.len() > 1).count(),
        }
    }

    /// No suggestion is two merchants, and none is the bank's own lines.
    /// Before the names were cut at store numbers and places, the first 14
    /// merchants made 13 groups, 9 of them split across several, and 6 groups
    /// were no merchant. A key of the first two words made one group of each
    /// pair that starts alike, such as `New York Times` and `New York Life`,
    /// and leaving out the word before a state made `ACME COFFEE TX` and
    /// `ACME BOOKS TX` one. A city kept after a merchant without a store
    /// number splits it, as `Joes Diner Springfield` from `Joes Diner`: the
    /// user merges those in one step.
    #[test]
    fn us_card_texts_group_by_merchant() {
        let merchants: std::collections::HashSet<_> = US_CARD_TEXTS
            .iter()
            .filter_map(|(_, merchant)| *merchant)
            .collect();
        let found = grouping(US_CARD_TEXTS);
        assert_eq!(merchants.len(), 24);
        assert_eq!(found.groups, 23);
        assert_eq!(found.not_merchants, 0);
        assert_eq!(found.mixed, 0);
        assert_eq!(found.split, 4);
    }
}
