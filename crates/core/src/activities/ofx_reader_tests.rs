use super::*;

/// One checking account statement as OFX 1.02 writes it: SGML, value
/// elements unclosed. Made-up values.
const SGML_STATEMENT: &str =
    include_str!("../../../statement-import/tests/fixtures/ofx/bank-statement-sgml.ofx");

/// The same statement as OFX 2.11 writes it: XML.
const XML_STATEMENT: &str =
    include_str!("../../../statement-import/tests/fixtures/ofx/bank-statement-xml.ofx");

fn wrap(body: &str) -> String {
    format!("OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX>{body}</OFX>")
}

fn bank_body(acctid: &str, transactions: &str) -> String {
    format!(
        "<BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>CAD\
         <BANKACCTFROM><BANKID>001<ACCTID>{acctid}<ACCTTYPE>SAVINGS</BANKACCTFROM>\
         <BANKTRANLIST>{transactions}</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1>"
    )
}

#[test]
fn sgml_and_xml_of_one_statement_read_the_same() {
    let sgml = read_ofx(SGML_STATEMENT.as_bytes()).expect("SGML reads");
    let xml = read_ofx(XML_STATEMENT.as_bytes()).expect("XML reads");
    assert_eq!(sgml, xml);

    let statement = &sgml.statements[0];
    assert_eq!(
        statement.kind,
        OfxAccountKind::Bank {
            bank_id: "021000021".into(),
            account_type: "CHECKING".into()
        }
    );
    assert_eq!(statement.account_id, "000123456789");
    assert_eq!(statement.currency.as_deref(), Some("USD"));
    assert_eq!(statement.transactions.len(), 3);
    let first = &statement.transactions[0];
    assert_eq!(first.trn_type, "DIRECTDEP");
    assert_eq!(first.posted, "20260105120000.000[-5:EST]");
    assert_eq!(first.amount, "2500.00");
    assert_eq!(first.fitid, "202601050001");
    assert_eq!(first.name.as_deref(), Some("ACME PAYROLL"));
    assert_eq!(first.memo.as_deref(), Some("Salary & bonus"));
}

#[test]
fn recognizes_ofx_by_content() {
    assert!(looks_like_ofx(SGML_STATEMENT.as_bytes()));
    assert!(looks_like_ofx(XML_STATEMENT.as_bytes()));
    assert!(looks_like_ofx(b"\xEF\xBB\xBF\r\n  ofxheader:100\n"));
    assert!(looks_like_ofx(b"<OFX><SIGNONMSGSRSV1>"));
    // The root tag may have whitespace before it closes, as the reader allows.
    assert!(looks_like_ofx(b"<OFX ><SIGNONMSGSRSV1>"));
    assert!(looks_like_ofx(b"<OFX\n><SIGNONMSGSRSV1>"));
    assert!(looks_like_ofx(b"<?xml version=\"1.0\"?>\n<OFX >"));
    assert!(!looks_like_ofx(b"<OFXFOO>"));
    assert!(!looks_like_ofx(b"<?xml version=\"1.0\"?><OFXFOO>"));
    assert!(!looks_like_ofx(b"Date,Type,Amount\n2026-01-01,DEPOSIT,1\n"));
    assert!(!looks_like_ofx(
        b"<?xml version=\"1.0\"?><Document></Document>"
    ));
    // A CSV mentioning OFX in a cell stays a CSV.
    assert!(!looks_like_ofx(b"Date,Amount,Note\n2026-01-01,1,<OFX>\n"));
    assert!(!looks_like_ofx(b"Date,Amount,Note\n2026-01-01,1,<OFX >\n"));
    assert!(!looks_like_ofx(
        b"Date,Note\n2026-01-01,<?OFX OFXHEADER=\"200\"?>\n"
    ));
    // A workbook storing the text uncompressed stays a workbook.
    assert!(!looks_like_ofx(b"PK\x03\x04<OFX><BANKMSGSRSV1>"));
}

#[test]
fn reads_windows_1252_text() {
    let mut content = wrap(&bank_body(
        "1",
        "<STMTTRN><TRNTYPE>POS<DTPOSTED>20260102<TRNAMT>-4<FITID>1<NAME>Caf?</STMTTRN>",
    ))
    .into_bytes();
    let at = content
        .iter()
        .position(|&b| b == b'?')
        .expect("placeholder");
    content[at] = 0xE9; // é in Windows-1252
    let document = read_ofx(&content).expect("reads");
    assert_eq!(
        document.statements[0].transactions[0].name.as_deref(),
        Some("Café")
    );
}

#[test]
fn an_empty_value_doesnt_swallow_the_elements_after_it() {
    let content = wrap(&bank_body(
        "1",
        "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-4<MEMO>\n<FITID>F1<NAME>Shop</STMTTRN>",
    ));
    let document = read_ofx(content.as_bytes()).expect("reads");
    let trn = &document.statements[0].transactions[0];
    assert_eq!(trn.memo, None);
    assert_eq!(trn.fitid, "F1");
    assert_eq!(trn.name.as_deref(), Some("Shop"));
}

#[test]
fn a_missing_transaction_end_tag_ends_at_the_next_transaction() {
    let content = wrap(&bank_body(
        "1",
        "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-4<FITID>F1\
         <STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20260103<TRNAMT>5<FITID>F2</STMTTRN>",
    ));
    let document = read_ofx(content.as_bytes()).expect("reads");
    let fitids: Vec<&str> = document.statements[0]
        .transactions
        .iter()
        .map(|t| t.fitid.as_str())
        .collect();
    assert_eq!(fitids, vec!["F1", "F2"]);
}

#[test]
fn reads_payee_currency_and_correction_elements() {
    let content = wrap(&bank_body(
        "1",
        "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-4<FITID>F2\
         <CORRECTFITID>F1<CORRECTACTION>REPLACE\
         <PAYEE><NAME>Utility Co<ADDR1>1 Main St<CITY>Town<STATE>ST<POSTALCODE>00000<PHONE>0</PAYEE>\
         <CURRENCY><CURRATE>1.35<CURSYM>EUR</CURRENCY></STMTTRN>\
         <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-4<FITID>F3\
         <ORIGCURRENCY><CURRATE>1.35<CURSYM>EUR</ORIGCURRENCY></STMTTRN>",
    ));
    let document = read_ofx(content.as_bytes()).expect("reads");
    let trns = &document.statements[0].transactions;
    assert_eq!(trns[0].name.as_deref(), Some("Utility Co"));
    assert_eq!(trns[0].currency.as_deref(), Some("EUR"));
    assert_eq!(trns[0].correct_fitid.as_deref(), Some("F1"));
    assert_eq!(trns[0].correct_action.as_deref(), Some("REPLACE"));
    // An original currency leaves the amount in the statement's currency.
    assert_eq!(trns[1].currency, None);
}

#[test]
fn reads_every_account_of_a_file() {
    let content = wrap(&format!(
        "{}{}<CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>CAD\
         <CCACCTFROM><ACCTID>4500XXXXXXXX1234</CCACCTFROM><BANKTRANLIST>\
         <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-9.99<FITID>C1</STMTTRN>\
         </BANKTRANLIST></CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1>",
        bank_body(
            "111",
            "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-1<FITID>A1</STMTTRN>"
        ),
        bank_body(
            "222",
            "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-1<FITID>A1</STMTTRN>"
        ),
    ));
    let document = read_ofx(content.as_bytes()).expect("reads");
    let accounts: Vec<(&str, bool)> = document
        .statements
        .iter()
        .map(|s| (s.account_id.as_str(), s.kind == OfxAccountKind::CreditCard))
        .collect();
    assert_eq!(
        accounts,
        vec![("111", false), ("222", false), ("4500XXXXXXXX1234", true)]
    );
}

#[test]
fn refuses_investment_statements() {
    let content = wrap(
        "<INVSTMTMSGSRSV1><INVSTMTTRNRS><INVSTMTRS><DTASOF>20260131<CURDEF>USD\
         <INVACCTFROM><BROKERID>broker.example<ACCTID>X1</INVACCTFROM>\
         <INVTRANLIST><DTSTART>20260101<DTEND>20260131</INVTRANLIST>\
         </INVSTMTRS></INVSTMTTRNRS></INVSTMTMSGSRSV1>",
    );
    let error = read_ofx(content.as_bytes()).expect_err("refused");
    assert!(
        error.to_string().contains("investment statement"),
        "{error}"
    );
}

#[test]
fn refuses_files_without_statements_or_transactions() {
    let signon_only = wrap("<SIGNONMSGSRSV1><SONRS><STATUS><CODE>15500<SEVERITY>ERROR</STATUS></SONRS></SIGNONMSGSRSV1>");
    assert!(read_ofx(signon_only.as_bytes())
        .expect_err("no statement")
        .to_string()
        .contains("no bank or credit card statement"));
    let empty = wrap(&bank_body("1", ""));
    assert!(read_ofx(empty.as_bytes())
        .expect_err("no transactions")
        .to_string()
        .contains("no transactions"));
    assert!(read_ofx(b"Date,Amount\n").is_err());
}

#[test]
fn a_truncated_file_keeps_what_it_has() {
    let content = "OFXHEADER:100\n\n<OFX>".to_string()
        + &bank_body(
            "1",
            "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20260102<TRNAMT>-4<FITID>F1</STMTTRN>",
        )
        .replace("</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1>", "");
    let document = read_ofx(content.as_bytes()).expect("reads");
    assert_eq!(document.statements[0].transactions[0].fitid, "F1");
}

#[test]
fn decodes_entities_and_keeps_bare_ampersands() {
    assert_eq!(
        decode_entities("AT&amp;T &lt;Co&gt; caf&#233; &#x41;"),
        "AT&T <Co> café A"
    );
    assert_eq!(decode_entities("Smith & Sons; Ltd"), "Smith & Sons; Ltd");
    // A `;` beyond the longest entity ends no entity.
    assert_eq!(decode_entities("&abcdefghijk;"), "&abcdefghijk;");
    let many = "&".repeat(100_000);
    assert_eq!(decode_entities(&many), many);
}
