//! Reads an Excel (.xlsx) statement into the text rows the CSV parser produces.
//!
//! The first visible worksheet is read from cell A1, so row and column positions
//! match a CSV saved from the same sheet. Cells become text:
//! - numbers use up to 15 significant digits, as Excel shows them, with the
//!   decimal separator the import's number settings read;
//! - date cells become `YYYY-MM-DD`, `YYYY-MM-DD HH:MM:SS`, or `HH:MM:SS` for a
//!   time alone;
//! - formula cells use the value last saved with the file;
//! - a merged range keeps its value in its first cell.

use std::io::Cursor;

use calamine::{DataRef, Reader, SheetType, SheetVisible, Xlsx, XlsxError};

use crate::errors::{Error, ValidationError};
use crate::Result;

/// ZIP local file header: an .xlsx workbook, or another ZIP-based file.
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
/// OLE compound file: a password-protected .xlsx, or an older .xls workbook.
const CFB_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Rows × columns read from A1 to the last value. Statements are far smaller;
/// the cap stops one far-off cell from allocating a whole sheet.
const MAX_CELLS: u64 = 5_000_000;

/// Unpacked bytes any one part of the workbook may declare. Opening a workbook
/// reads its shared strings and styles whole, before the cell cap applies, so
/// a few megabytes of compressed text could otherwise unpack to gigabytes. The
/// `zip` reader stops at the declared size, so checking it bounds what is read.
const MAX_PART_SIZE: u64 = 64 * 1024 * 1024;

/// Bytes of cell text read from the sheet. A shared string is copied for each
/// cell that uses it, so a long one used by many cells could otherwise fill
/// memory from a small file that passes both caps above. 64 MiB is the most
/// text a CSV upload can carry to the web server; statements are far smaller.
const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;

/// Whether the bytes are a spreadsheet container rather than CSV text.
pub(crate) fn is_spreadsheet(content: &[u8]) -> bool {
    content.starts_with(ZIP_MAGIC) || content.starts_with(CFB_MAGIC)
}

/// Reads the first visible worksheet into rows of text cells, writing a number
/// cell's fraction after `decimal_separator`.
pub(crate) fn read_xlsx_rows(content: &[u8], decimal_separator: char) -> Result<Vec<Vec<String>>> {
    check_part_sizes(content)?;
    let mut workbook = Xlsx::new(Cursor::new(content)).map_err(open_error)?;
    let sheet = workbook
        .sheets_metadata()
        .iter()
        .find(|sheet| sheet.typ == SheetType::WorkSheet && sheet.visible == SheetVisible::Visible)
        .map(|sheet| sheet.name.clone())
        .ok_or_else(empty)?;

    let mut cells = workbook
        .worksheet_cells_reader(&sheet)
        .map_err(|_| unreadable())?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut width = 0usize;
    let mut height = 0usize;
    let mut text_bytes = 0u64;
    while let Some(cell) = cells.next_cell().map_err(|_| unreadable())? {
        let text = cell_text(cell.get_value(), decimal_separator);
        if text.is_empty() {
            continue;
        }
        text_bytes += text.len() as u64;
        if text_bytes > MAX_TEXT_BYTES {
            return Err(invalid("The spreadsheet is too large to import."));
        }
        let (row, col) = cell.get_position();
        let (row, col) = (row as usize, col as usize);
        width = width.max(col + 1);
        height = height.max(row + 1);
        if (height as u64).saturating_mul(width as u64) > MAX_CELLS {
            return Err(invalid("The spreadsheet is too large to import."));
        }
        if rows.len() <= row {
            rows.resize_with(row + 1, Vec::new);
        }
        let cells_in_row = &mut rows[row];
        if cells_in_row.len() <= col {
            cells_in_row.resize(col + 1, String::new());
        }
        cells_in_row[col] = text;
    }

    if rows.is_empty() {
        return Err(empty());
    }
    // Every row spans the sheet's used columns, as in a CSV saved from it.
    for row in &mut rows {
        row.resize(width, String::new());
    }
    Ok(rows)
}

/// Refuses a workbook with a part that would unpack past `MAX_PART_SIZE`,
/// reading only the archive's directory. calamine opens the same bytes with the
/// same `zip` reader, so a file that has no readable directory here, such as an
/// OLE file, is left to calamine, which tells a password-protected workbook
/// from an older `.xls`. A ZIP found after an OLE header is checked too.
fn check_part_sizes(content: &[u8]) -> Result<()> {
    let Ok(archive) = zip::ZipArchive::new(Cursor::new(content)) else {
        return Ok(());
    };
    for index in 0..archive.len() {
        let part = archive.by_index_data(index).map_err(|_| unreadable())?;
        if part.size() > MAX_PART_SIZE {
            return Err(invalid("The spreadsheet is too large to import."));
        }
    }
    Ok(())
}

fn cell_text(value: &DataRef<'_>, decimal_separator: char) -> String {
    match value {
        DataRef::Empty => String::new(),
        DataRef::String(text) => text.clone(),
        DataRef::SharedString(text) => (*text).to_string(),
        DataRef::Int(number) => number.to_string(),
        DataRef::Float(number) => float_text(*number, decimal_separator),
        DataRef::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_string(),
        DataRef::DateTime(date) if date.is_duration() => date
            .as_duration()
            .map(|duration| {
                let seconds = duration.num_seconds();
                let sign = if seconds < 0 { "-" } else { "" };
                let seconds = seconds.unsigned_abs();
                format!(
                    "{sign}{}:{:02}:{:02}",
                    seconds / 3600,
                    seconds % 3600 / 60,
                    seconds % 60
                )
            })
            .unwrap_or_else(|| float_text(date.as_f64(), decimal_separator)),
        DataRef::DateTime(date) => match date.as_datetime() {
            Some(datetime) if date.as_f64() < 1.0 => datetime.format("%H:%M:%S").to_string(),
            Some(datetime) if datetime.time() == chrono::NaiveTime::MIN => {
                datetime.format("%Y-%m-%d").to_string()
            }
            Some(datetime) => datetime.format("%Y-%m-%d %H:%M:%S").to_string(),
            None => float_text(date.as_f64(), decimal_separator),
        },
        DataRef::DateTimeIso(text) | DataRef::DurationIso(text) => text.clone(),
        DataRef::Error(error) => error.to_string(),
    }
}

/// Excel keeps 15 significant digits, so a saved 0.30000000000000004 shows as 0.3.
fn float_text(number: f64, decimal_separator: char) -> String {
    let rounded = format!("{number:.14e}").parse::<f64>().unwrap_or(number);
    if rounded == 0.0 {
        // Also drops the sign of -0.
        "0".to_string()
    } else {
        rounded
            .to_string()
            .replace('.', &decimal_separator.to_string())
    }
}

fn open_error(error: XlsxError) -> Error {
    match error {
        XlsxError::Password => Error::Validation(ValidationError::SpreadsheetPasswordProtected),
        _ => unreadable(),
    }
}

fn unreadable() -> Error {
    Error::Validation(ValidationError::SpreadsheetUnreadable)
}

fn empty() -> Error {
    Error::Validation(ValidationError::SpreadsheetEmpty)
}

fn invalid(message: &str) -> Error {
    Error::Validation(ValidationError::InvalidInput(message.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::activities::{parse_statement, ParseConfig};

    /// Style indexes in `STYLES`: 0 general, 1 date, 2 date and time, 3 time, 4 duration.
    const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<numFmts count="1"><numFmt numFmtId="164" formatCode="[h]:mm:ss"/></numFmts>
<cellXfs count="5"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="22"/><xf numFmtId="20"/><xf numFmtId="164"/></cellXfs>
</styleSheet>"#;

    /// Builds an .xlsx whose sheets hold the given `<sheetData>` rows, in order.
    /// A sheet named with a leading `~` is hidden.
    fn workbook(sheets: &[(&str, &str)], shared_strings: &[&str]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        let mut add = |name: &str, body: &str| {
            zip.start_file(name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        };
        add(
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
        );
        let mut entries = String::new();
        let mut rels = String::new();
        for (index, (name, _)) in sheets.iter().enumerate() {
            let id = index + 1;
            let (name, state) = match name.strip_prefix('~') {
                Some(name) => (name, r#" state="hidden""#),
                None => (*name, ""),
            };
            entries.push_str(&format!(
                r#"<sheet name="{name}" sheetId="{id}"{state} r:id="rId{id}"/>"#
            ));
            rels.push_str(&format!(
                r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{id}.xml"/>"#
            ));
        }
        add(
            "xl/workbook.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{entries}</sheets></workbook>"#
            ),
        );
        add(
            "xl/_rels/workbook.xml.rels",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            ),
        );
        add("xl/styles.xml", STYLES);
        let strings: String = shared_strings
            .iter()
            .map(|text| format!("<si><t>{text}</t></si>"))
            .collect();
        add(
            "xl/sharedStrings.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{strings}</sst>"#
            ),
        );
        for (index, (_, rows)) in sheets.iter().enumerate() {
            add(
                &format!("xl/worksheets/sheet{}.xml", index + 1),
                &format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
                ),
            );
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_a_statement_into_the_rows_a_csv_would_give() {
        // Row 1 is a title in B1, row 2 is blank, headers start in row 3 at
        // column B, and C4 is empty.
        let content = workbook(
            &[(
                "Statement",
                r#"<row r="1"><c r="B1" t="s"><v>0</v></c></row>
<row r="3"><c r="B3" t="s"><v>1</v></c><c r="C3" t="s"><v>2</v></c><c r="D3" t="s"><v>3</v></c></row>
<row r="4"><c r="B4" s="1"><v>45672</v></c><c r="D4"><v>1234.5</v></c></row>
<row r="5"><c r="B5" s="2"><v>45672.5625</v></c><c r="C5" t="inlineStr"><is><t>Interest</t></is></c><c r="D5"><f>D4*2</f><v>2469</v></c></row>"#,
            )],
            &["PPF statement", "Date", "Description", "Amount"],
        );

        let result = parse_statement(
            &content,
            &ParseConfig {
                skip_top_rows: Some(1),
                delimiter: Some(";".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        // A blank header is named after its column, as in a CSV.
        assert_eq!(
            result.headers,
            vec!["Column1", "Date", "Description", "Amount"]
        );
        assert_eq!(
            result.rows,
            vec![
                vec!["", "2025-01-15", "", "1234.5"],
                vec!["", "2025-01-15 13:30:00", "Interest", "2469"],
            ]
        );
        assert_eq!(result.row_count, 2);
        assert!(result.errors.is_empty());
        // The CSV delimiter setting is left for the next CSV file.
        assert_eq!(result.detected_config.delimiter.as_deref(), Some(";"));
    }

    #[test]
    fn writes_cells_as_excel_shows_them() {
        let content = workbook(
            &[(
                "Sheet1",
                r#"<row r="1"><c r="A1"><v>0.30000000000000004</v></c><c r="B1"><v>-0</v></c><c r="C1"><v>1E+20</v></c><c r="D1"><v>-42</v></c></row>
<row r="2"><c r="A2" t="b"><v>1</v></c><c r="B2" t="e"><v>#N/A</v></c><c r="C2" s="3"><v>0.6045138888888889</v></c><c r="D2" s="4"><v>1.5</v></c><c r="E2" s="4"><v>-0.020833333333333332</v></c><c r="F2" t="e"><v>#SPILL!</v></c></row>"#,
            )],
            &[],
        );

        let rows = read_xlsx_rows(&content, '.').unwrap();

        assert_eq!(
            rows,
            vec![
                vec!["0.3", "0", "100000000000000000000", "-42", "", ""],
                vec!["TRUE", "#N/A", "14:30:30", "36:00:00", "-0:30:00", "#SPILL!"],
            ]
        );
    }

    #[test]
    fn writes_numbers_with_the_decimal_separator_the_import_reads() {
        // A typed number and a text cell, under settings saved for comma decimals.
        let content = workbook(
            &[(
                "Sheet1",
                r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
<row r="2"><c r="A2"><v>1234.5</v></c><c r="B2" t="s"><v>2</v></c></row>"#,
            )],
            &["Typed", "Text", "1234,5"],
        );

        for (decimal, thousands) in [
            (Some(","), None),
            (None, Some(".")),
            (Some("auto"), Some(".")),
        ] {
            let config = ParseConfig {
                decimal_separator: decimal.map(str::to_string),
                thousands_separator: thousands.map(str::to_string),
                ..Default::default()
            };
            let result = parse_statement(&content, &config).unwrap();
            assert_eq!(
                result.rows,
                vec![vec!["1234,5", "1234,5"]],
                "{decimal:?} {thousands:?}"
            );
        }
        for (decimal, thousands) in [
            (None, None),
            (Some("auto"), Some("auto")),
            (Some("."), Some(".")),
        ] {
            let config = ParseConfig {
                decimal_separator: decimal.map(str::to_string),
                thousands_separator: thousands.map(str::to_string),
                ..Default::default()
            };
            let result = parse_statement(&content, &config).unwrap();
            assert_eq!(
                result.rows,
                vec![vec!["1234.5", "1234,5"]],
                "{decimal:?} {thousands:?}"
            );
        }
    }

    #[test]
    fn reads_the_first_visible_worksheet() {
        let content = workbook(
            &[
                (
                    "~Hidden",
                    r#"<row r="1"><c r="A1" t="s"><v>0</v></c></row>"#,
                ),
                (
                    "Visible",
                    r#"<row r="1"><c r="A1" t="s"><v>1</v></c></row>"#,
                ),
            ],
            &["hidden", "visible"],
        );

        assert_eq!(
            read_xlsx_rows(&content, '.').unwrap(),
            vec![vec!["visible"]]
        );
    }

    #[test]
    fn refuses_a_sheet_whose_used_range_is_too_large() {
        let content = workbook(
            &[(
                "Sheet1",
                r#"<row r="1"><c r="A1"><v>1</v></c></row>
<row r="1048576"><c r="XFD1048576"><v>1</v></c></row>"#,
            )],
            &[],
        );

        let error = read_xlsx_rows(&content, '.').unwrap_err();
        assert!(
            matches!(error, Error::Validation(ValidationError::InvalidInput(_))),
            "{error}"
        );
    }

    #[test]
    fn refuses_a_part_that_unpacks_too_large() {
        // A shared string table that compresses to well under a megabyte.
        let text = "a".repeat(MAX_PART_SIZE as usize);
        let content = workbook(
            &[("Sheet1", r#"<row r="1"><c r="A1"><v>1</v></c></row>"#)],
            &[&text],
        );
        assert!(content.len() < 1024 * 1024);

        // Also behind an OLE header, which calamine passes over to open the ZIP.
        let mut behind_ole = CFB_MAGIC.to_vec();
        behind_ole.extend([0; 504]);
        behind_ole.extend(&content);

        for content in [content, behind_ole] {
            let error = read_xlsx_rows(&content, '.').unwrap_err();
            assert!(
                matches!(error, Error::Validation(ValidationError::InvalidInput(_))),
                "{error}"
            );
        }
    }

    #[test]
    fn refuses_a_sheet_whose_cells_hold_too_much_text() {
        // One shared string of 1 MiB, used by just enough cells to pass the cap.
        let text = "a".repeat(1024 * 1024);
        let cells: String = (1..=MAX_TEXT_BYTES as usize / text.len() + 1)
            .map(|row| format!(r#"<row r="{row}"><c r="A{row}" t="s"><v>0</v></c></row>"#))
            .collect();
        let content = workbook(&[("Sheet1", &cells)], &[&text]);
        assert!(content.len() < 64 * 1024);

        // Not `unwrap_err`: a failure would print every row it read.
        assert!(matches!(
            read_xlsx_rows(&content, '.'),
            Err(Error::Validation(ValidationError::InvalidInput(_)))
        ));
    }

    #[test]
    fn keeps_a_repeated_header_as_a_csv_does() {
        // Repeated names become unique; the last copy keeps the plain name.
        let workbook = workbook(
            &[(
                "Sheet1",
                r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>1</v></c></row>
<row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>1</v></c><c r="C2"><v>2</v></c></row>"#,
            )],
            &["Date", "Amount", "2025-01-15"],
        );
        let csv = b"Date,Amount,Amount\n2025-01-15,1,2".to_vec();

        for content in [workbook, csv] {
            let result = parse_statement(&content, &ParseConfig::default()).unwrap();
            assert_eq!(result.headers, vec!["Date", "Amount (1)", "Amount"]);
            assert_eq!(result.rows, vec![vec!["2025-01-15", "1", "2"]]);
            assert!(result.errors.is_empty());
        }
    }

    #[test]
    fn names_a_workbook_with_nothing_on_its_first_visible_sheet() {
        let filled = r#"<row r="1"><c r="A1"><v>1</v></c></row>"#;
        for sheets in [
            vec![("Sheet1", "")],
            vec![("Sheet1", ""), ("Sheet2", filled)],
            vec![("~Sheet1", filled)],
        ] {
            let error = parse_statement(&workbook(&sheets, &[]), &ParseConfig::default())
                .unwrap_err()
                .public_error();
            assert_eq!(error.error_code, "SPREADSHEET_EMPTY", "{sheets:?}");
        }
    }

    #[test]
    fn names_a_spreadsheet_it_cannot_read() {
        let mut other_zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        other_zip
            .start_file("notes.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        let other_zip = other_zip.finish().unwrap().into_inner();
        let mut old_xls = CFB_MAGIC.to_vec();
        old_xls.extend([0; 504]);

        for content in [other_zip, old_xls] {
            assert!(matches!(
                parse_statement(&content, &ParseConfig::default()),
                Err(Error::Validation(ValidationError::SpreadsheetUnreadable))
            ));
        }
    }

    #[test]
    fn names_a_password_protected_workbook() {
        assert!(matches!(
            open_error(XlsxError::Password),
            Error::Validation(ValidationError::SpreadsheetPasswordProtected)
        ));
        let public = open_error(XlsxError::Password).public_error();
        assert_eq!(
            public.error_code,
            crate::errors::SPREADSHEET_PASSWORD_PROTECTED
        );
        assert_eq!(
            Error::Validation(ValidationError::SpreadsheetUnreadable)
                .public_error()
                .error_code,
            crate::errors::SPREADSHEET_UNREADABLE
        );
    }

    #[test]
    fn detects_and_interprets_a_wealthsimple_export_saved_as_a_workbook() {
        // The export's header with made-up values, as Excel saves it: a date
        // cell, a time cell and number cells.
        let header = [
            "effective_date",
            "effective_time",
            "settlement_date",
            "account_id",
            "account_name",
            "account_type",
            "activity_type",
            "activity_sub_type",
            "description",
            "direction",
            "symbol",
            "underlying symbol",
            "name",
            "currency",
            "quantity",
            "unit_price",
            "commission",
            "net_cash_amount",
        ];
        let text = |reference: &str, value: &str| {
            format!(r#"<c r="{reference}" t="inlineStr"><is><t>{value}</t></is></c>"#)
        };
        let column = |index: usize| char::from(b'A' + index as u8);
        let header_row: String = header
            .iter()
            .enumerate()
            .map(|(index, name)| text(&format!("{}1", column(index)), name))
            .collect();
        let deposit = [
            r#"<c r="A2" s="1"><v>45672</v></c>"#.to_string(),
            r#"<c r="B2" s="3"><v>0.5</v></c>"#.to_string(),
            text("D2", "WK0000001CAD"),
            text("F2", "TFSA"),
            text("G2", "MoneyMovement"),
            text("H2", "EFT"),
            text("N2", "CAD"),
            r#"<c r="O2"><v>1500.5</v></c>"#.to_string(),
            r#"<c r="R2"><v>1500.5</v></c>"#.to_string(),
        ]
        .concat();
        let content = workbook(
            &[(
                "Activities",
                &format!(r#"<row r="1">{header_row}</row><row r="2">{deposit}</row>"#),
            )],
            &[],
        );

        let parsed = parse_statement(&content, &ParseConfig::default()).unwrap();
        assert_eq!(parsed.detected_importers, vec!["wealthsimple"]);

        // Comma decimals chosen for another file must not change the export's
        // numbers: the cell is still 1500.5, not 15005.
        let request: crate::activities::InterpretStatementRequest =
            serde_json::from_value(serde_json::json!({
                "importer": "wealthsimple",
                "parseConfig": { "decimalSeparator": ",", "thousandsSeparator": "." },
                "timezone": "America/Toronto"
            }))
            .unwrap();
        let statement = crate::activities::interpret_statement(&content, request).unwrap();
        let deposit = &statement.activities[0];
        assert_eq!(deposit.activity_type.as_deref(), Some("DEPOSIT"));
        assert_eq!(deposit.account_id.as_deref(), Some("WK0000001CAD"));
        assert_eq!(deposit.amount, Some(rust_decimal::Decimal::new(15005, 1)));
        // The date cell and the time cell (noon) read as one local time.
        assert_eq!(deposit.date, "2025-01-15T17:00:00.000Z");
        assert!(statement.diagnostics.is_empty());
    }

    #[test]
    fn reads_a_schwab_history_saved_as_a_workbook_under_its_title() {
        // Schwab's title line in A1 above the header, with made-up values.
        let text = |reference: &str, value: &str| {
            format!(r#"<c r="{reference}" t="inlineStr"><is><t>{value}</t></is></c>"#)
        };
        let row = |number: usize, cells: &[&str]| -> String {
            let cells: String = cells
                .iter()
                .enumerate()
                .filter(|(_, value)| !value.is_empty())
                .map(|(index, value)| {
                    text(
                        &format!("{}{number}", char::from(b'A' + index as u8)),
                        value,
                    )
                })
                .collect();
            format!(r#"<row r="{number}">{cells}</row>"#)
        };
        let rows = [
            row(
                1,
                &["Transactions for account Individual ...123 as of 04/04/2026"],
            ),
            row(
                2,
                &[
                    "Date",
                    "Action",
                    "Symbol",
                    "Description",
                    "Quantity",
                    "Price",
                    "Fees &amp; Comm",
                    "Amount",
                ],
            ),
            row(
                3,
                &[
                    "04/01/2026",
                    "Buy",
                    "SMPL",
                    "SAMPLE CORP",
                    "5",
                    "$30.00",
                    "",
                    "-$150.00",
                ],
            ),
            // The same day as a typed date cell, as Excel saves it.
            row(
                4,
                &[
                    "",
                    "Buy",
                    "SMPL",
                    "SAMPLE CORP",
                    "5",
                    "$30.00",
                    "",
                    "-$150.00",
                ],
            )
            .replace(
                "<row r=\"4\">",
                r#"<row r="4"><c r="A4" s="1"><v>46113</v></c>"#,
            ),
            // And as a cell that stores the date as ISO text.
            row(
                5,
                &[
                    "",
                    "Buy",
                    "SMPL",
                    "SAMPLE CORP",
                    "5",
                    "$30.00",
                    "",
                    "-$150.00",
                ],
            )
            .replace(
                "<row r=\"5\">",
                r#"<row r="5"><c r="A5" t="d"><v>2026-04-01T00:00:00</v></c>"#,
            ),
        ]
        .concat();
        let content = workbook(&[("Transactions", &rows)], &[]);

        let parsed = parse_statement(&content, &ParseConfig::default()).unwrap();
        assert_eq!(parsed.headers[0], "Date");
        assert_eq!(parsed.detected_importers, vec!["schwab"]);

        let request: crate::activities::InterpretStatementRequest =
            serde_json::from_value(serde_json::json!({
                "importer": "schwab",
                "timezone": "Europe/Berlin"
            }))
            .unwrap();
        let statement = crate::activities::interpret_statement(&content, request).unwrap();
        let buy = &statement.activities[0];
        assert_eq!(buy.activity_type.as_deref(), Some("BUY"));
        assert_eq!(buy.amount, Some(rust_decimal::Decimal::new(15000, 2)));
        // Text and typed dates are both local midnight, so they key alike.
        assert_eq!(buy.date, "2026-03-31T22:00:00.000Z");
        assert_eq!(statement.activities[1].date, buy.date);
        assert_eq!(statement.activities[2].date, buy.date);
    }

    #[test]
    fn leaves_csv_text_to_the_csv_reader() {
        assert!(!is_spreadsheet(b"Date,Amount\n2025-01-15,10"));
        assert!(!is_spreadsheet(b""));
    }
}
