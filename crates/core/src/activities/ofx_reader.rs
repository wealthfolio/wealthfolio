//! Reads OFX and QFX files (OFX 1.x SGML and 2.x XML) into the typed records
//! of `wealthfolio_statement_import::ofx`.
//!
//! Both versions share one lenient reader. SGML leaves its value elements
//! unclosed (`<TRNAMT>-12.50`) and XML closes them; the reader closes an
//! element when its parent ends or a sibling starts, which reads both. Only
//! bank (`STMTRS`) and credit card (`CCSTMTRS`) statements are read; a file
//! with an investment statement is refused.

use wealthfolio_statement_import::ofx::{
    OfxAccountKind, OfxDocument, OfxStatement, OfxTransaction,
};

use crate::errors::{Error, ValidationError};
use crate::Result;

/// How far into a file to look for an OFX signature.
const SNIFF_BYTES: usize = 4096;

/// Whether the content is an OFX or QFX file: it opens with an OFX 1.x header,
/// an `<OFX>` root, or an XML declaration followed by OFX 2.x's processing
/// instruction or root. Text further in, such as a CSV cell, doesn't count,
/// and a spreadsheet never is, whatever text its container stores.
pub fn looks_like_ofx(content: &[u8]) -> bool {
    if super::xlsx_reader::is_spreadsheet(content) {
        return false;
    }
    let head = decode(&content[..content.len().min(SNIFF_BYTES)]).to_ascii_uppercase();
    let start = head.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    start.starts_with("OFXHEADER")
        || opens_ofx_root(start)
        || start.starts_with("<?OFX")
        || (start.starts_with("<?XML")
            && (head.contains("<?OFX")
                || head
                    .match_indices("<OFX")
                    .any(|(at, _)| opens_ofx_root(&head[at..]))))
}

/// Whether the text opens with the `<OFX` root tag, closed or followed by
/// whitespace, as the reader takes it (`<OFX>`, `<OFX >`).
fn opens_ofx_root(text: &str) -> bool {
    text.strip_prefix("<OFX")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|next| next == '>' || next.is_ascii_whitespace())
}

/// Reads the bank and credit card statements of an OFX file.
pub fn read_ofx(content: &[u8]) -> Result<OfxDocument> {
    let text = decode(content);
    let root = parse_elements(&text);
    let Some(ofx) = root.find("OFX") else {
        return Err(OfxRefusal::NotOfx.into());
    };

    if ofx.find("INVSTMTRS").is_some() {
        return Err(OfxRefusal::InvestmentStatement.into());
    }

    let mut statements = Vec::new();
    ofx.visit(&mut |element| match element.name.as_str() {
        "STMTRS" => statements.push(bank_statement(element)),
        "CCSTMTRS" => statements.push(card_statement(element)),
        _ => {}
    });

    if statements.is_empty() {
        return Err(OfxRefusal::NoStatement.into());
    }
    if statements.iter().all(|s| s.transactions.is_empty()) {
        return Err(OfxRefusal::NoTransactions.into());
    }
    Ok(OfxDocument { statements })
}

/// Why an OFX file can't be imported. Fixed text with nothing from the file,
/// so it is safe to show to clients (see `Error::public_error`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OfxRefusal {
    #[error("This file isn't an OFX statement: it has no <OFX> element.")]
    NotOfx,
    #[error(
        "This OFX file contains an investment statement. Only bank and credit card statements \
         can be imported from OFX for now; export the account's activity as CSV instead."
    )]
    InvestmentStatement,
    #[error("This OFX file has no bank or credit card statement to import.")]
    NoStatement,
    #[error("This OFX statement has no transactions.")]
    NoTransactions,
}

impl OfxRefusal {
    /// A stable code for clients.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotOfx => "OFX_NOT_A_STATEMENT",
            Self::InvestmentStatement => "OFX_INVESTMENT_STATEMENT",
            Self::NoStatement => "OFX_NO_STATEMENT",
            Self::NoTransactions => "OFX_NO_TRANSACTIONS",
        }
    }
}

impl From<OfxRefusal> for Error {
    fn from(refusal: OfxRefusal) -> Self {
        Error::Validation(ValidationError::Ofx(refusal))
    }
}

/// The encoding a byte-order mark names; else UTF-8 when the bytes are,
/// else Windows-1252: what OFX 1.x files declare with `CHARSET:1252`, and a
/// superset of the Latin-1 others declare. A declared charset isn't trusted:
/// real files label UTF-8 as 1252.
fn decode(content: &[u8]) -> String {
    if let Some((encoding, bom_length)) = encoding_rs::Encoding::for_bom(content) {
        return encoding
            .decode_without_bom_handling(&content[bom_length..])
            .0
            .into_owned();
    }
    match std::str::from_utf8(content) {
        Ok(text) => text.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(content).0.into_owned(),
    }
}

fn bank_statement(stmtrs: &Element) -> OfxStatement {
    let account = stmtrs.find("BANKACCTFROM");
    let field = |name: &str| {
        account
            .and_then(|a| a.text_of(name))
            .unwrap_or_default()
            .to_string()
    };
    OfxStatement {
        kind: OfxAccountKind::Bank {
            bank_id: field("BANKID"),
            account_type: field("ACCTTYPE"),
        },
        account_id: field("ACCTID"),
        currency: stmtrs.text_of("CURDEF").map(str::to_string),
        transactions: transactions(stmtrs),
    }
}

fn card_statement(ccstmtrs: &Element) -> OfxStatement {
    OfxStatement {
        kind: OfxAccountKind::CreditCard,
        account_id: ccstmtrs
            .find("CCACCTFROM")
            .and_then(|a| a.text_of("ACCTID"))
            .unwrap_or_default()
            .to_string(),
        currency: ccstmtrs.text_of("CURDEF").map(str::to_string),
        transactions: transactions(ccstmtrs),
    }
}

/// The statement's transactions. Its parts are looked up below it rather
/// than as its children, since a file that leaves aggregates unclosed nests
/// each in the one before.
fn transactions(statement: &Element) -> Vec<OfxTransaction> {
    let Some(list) = statement.find("BANKTRANLIST") else {
        return Vec::new();
    };
    list.children
        .iter()
        .filter(|e| e.name == "STMTTRN")
        .map(|trn| {
            let text = |name: &str| trn.text_of(name).map(str::to_string);
            OfxTransaction {
                trn_type: text("TRNTYPE").unwrap_or_default(),
                posted: text("DTPOSTED").unwrap_or_default(),
                amount: text("TRNAMT").unwrap_or_default(),
                fitid: text("FITID").unwrap_or_default(),
                name: text("NAME").or_else(|| {
                    trn.child("PAYEE")
                        .and_then(|p| p.text_of("NAME"))
                        .map(str::to_string)
                }),
                memo: text("MEMO"),
                // An ORIGCURRENCY leaves the amount in the statement's currency.
                currency: trn
                    .child("CURRENCY")
                    .and_then(|c| c.text_of("CURSYM"))
                    .map(str::to_string),
                correct_fitid: text("CORRECTFITID"),
                correct_action: text("CORRECTACTION"),
            }
        })
        .collect()
}

/// An element: its upper-cased name, its text when it holds a value, and
/// its child elements.
#[derive(Debug, Default)]
struct Element {
    name: String,
    text: Option<String>,
    children: Vec<Element>,
}

impl Element {
    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|e| e.name == name)
    }

    /// The trimmed, non-empty text of a child element.
    fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name)
            .and_then(|e| e.text.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }

    /// The first element with this name, depth first, this one included.
    fn find(&self, name: &str) -> Option<&Element> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|e| e.find(name))
    }

    /// Calls `f` on every element below this one, depth first.
    fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Element)) {
        for child in &self.children {
            f(child);
            child.visit(f);
        }
    }
}

enum Token {
    Start(String),
    End(String),
    /// `<NAME/>`.
    Empty(String),
    Text(String),
}

/// The OFX aggregates a bank or credit card statement file holds: elements
/// that contain other elements. Every other element holds a value.
const AGGREGATES: [&str; 30] = [
    "OFX",
    "SIGNONMSGSRSV1",
    "SONRS",
    "STATUS",
    "FI",
    "BANKMSGSRSV1",
    "STMTTRNRS",
    "STMTRS",
    "STMTENDRS",
    "BANKACCTFROM",
    "BANKACCTTO",
    "BANKTRANLIST",
    "STMTTRN",
    "PAYEE",
    "CURRENCY",
    "ORIGCURRENCY",
    "LEDGERBAL",
    "AVAILBAL",
    "BALLIST",
    "BAL",
    "CREDITCARDMSGSRSV1",
    "CCSTMTTRNRS",
    "CCSTMTRS",
    "CCSTMTENDRS",
    "CCACCTFROM",
    "CCACCTTO",
    "INVSTMTMSGSRSV1",
    "INVSTMTTRNRS",
    "INVSTMTRS",
    "SECLISTMSGSRSV1",
];

/// Builds the element tree. A value element ends at the next tag, so SGML's
/// unclosed values (`<TRNAMT>-12.50`), empty values and XML's closed ones
/// read alike. An aggregate ends at its end tag, at the end tag of an
/// aggregate around it, or where the next aggregate of its name starts, so
/// a file that leaves out end tags still reads.
fn parse_elements(text: &str) -> Element {
    let mut stack: Vec<Element> = vec![Element::default()];
    for token in tokens(text) {
        let starts_element = matches!(token, Token::Start(_) | Token::Empty(_));
        if starts_element
            && stack.len() > 1
            && stack
                .last()
                .is_some_and(|e| !AGGREGATES.contains(&e.name.as_str()))
        {
            close(&mut stack);
        }
        match token {
            Token::Start(name) => {
                if let Some(open) = stack.iter().skip(1).rposition(|e| e.name == name) {
                    while stack.len() > open + 1 {
                        close(&mut stack);
                    }
                }
                stack.push(Element {
                    name,
                    ..Element::default()
                });
            }
            Token::Empty(name) => {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Element {
                        name,
                        ..Element::default()
                    });
                }
            }
            Token::Text(value) => {
                if let Some(top) = stack.last_mut() {
                    match &mut top.text {
                        Some(existing) => existing.push_str(&value),
                        None => top.text = Some(value),
                    }
                }
            }
            Token::End(name) => {
                // A stray end tag is ignored; otherwise everything opened
                // since its start tag closes with it.
                if let Some(open) = stack.iter().skip(1).rposition(|e| e.name == name) {
                    while stack.len() > open + 1 {
                        close(&mut stack);
                    }
                }
            }
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop().unwrap_or_default()
}

fn close(stack: &mut Vec<Element>) {
    if let Some(element) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(element);
        }
    }
}

/// Splits the text into tags and text, skipping the OFX 1.x header,
/// processing instructions, comments and declarations.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = match text.find('<') {
        Some(start) => &text[start..],
        None => return out,
    };
    while !rest.is_empty() {
        if let Some(tag) = rest.strip_prefix('<') {
            let skip_to = |end: &str| tag.find(end).map(|i| i + end.len());
            let consumed = if tag.starts_with('?') {
                skip_to("?>")
            } else if tag.starts_with("!--") {
                skip_to("-->")
            } else if tag.starts_with('!') {
                skip_to(">")
            } else if let Some(end) = tag.find('>') {
                let inner = tag[..end].trim();
                if let Some(name) = inner.strip_prefix('/') {
                    out.push(Token::End(tag_name(name)));
                } else if let Some(name) = inner.strip_suffix('/') {
                    out.push(Token::Empty(tag_name(name)));
                } else if !inner.is_empty() {
                    out.push(Token::Start(tag_name(inner)));
                }
                Some(end + 1)
            } else {
                None
            };
            // An unterminated tag ends the document.
            let Some(consumed) = consumed else { break };
            rest = &tag[consumed..];
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let value = rest[..end].trim();
            if !value.is_empty() {
                out.push(Token::Text(decode_entities(value)));
            }
            rest = &rest[end..];
        }
    }
    out
}

/// The tag's name, upper-cased, without attributes.
fn tag_name(inner: &str) -> String {
    inner
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase()
}

/// XML's five named entities and numeric references. Anything else, such as
/// a bare `&` in an SGML file, stays as written.
fn decode_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        // An entity is at most 10 characters, so look no further: a value full
        // of bare `&` would otherwise rescan its rest at each one.
        let semi = after.bytes().take(11).position(|byte| byte == b';');
        let decoded = semi.and_then(|semi| {
            let entity = &after[..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity.strip_prefix('#').and_then(|num| {
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => num.parse().ok(),
                    };
                    code.and_then(char::from_u32)
                }),
            };
            ch.map(|c| (c, semi + 1))
        });
        match decoded {
            Some((ch, len)) => {
                out.push(ch);
                rest = &after[len..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "ofx_reader_tests.rs"]
mod tests;
