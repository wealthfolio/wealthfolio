//! Reads every OFX and QFX file under `OFX_SAMPLES_DIR` the way the import
//! does, and prints what each one gave. Real exports aren't committed, so the
//! test is ignored; run it with
//! `OFX_SAMPLES_DIR=db/ofx-samples cargo test -p wealthfolio-core --test ofx_samples -- --ignored --nocapture`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wealthfolio_core::activities::{interpret_statement, parse_csv, ParseConfig};

fn sample_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read samples dir")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sample_files(&path, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ofx") || e.eq_ignore_ascii_case("qfx"))
        {
            out.push(path);
        }
    }
}

#[test]
#[ignore = "needs OFX_SAMPLES_DIR with real exports"]
fn reads_the_sample_files() {
    let dir = PathBuf::from(std::env::var("OFX_SAMPLES_DIR").expect("OFX_SAMPLES_DIR"));
    let dir = if dir.is_absolute() {
        dir
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir)
    };
    let mut files = Vec::new();
    sample_files(&dir, &mut files);
    assert!(!files.is_empty(), "no samples in {}", dir.display());

    // (TRNTYPE, sign) -> activity type, over every file.
    let mut mapping: BTreeMap<(String, &str, String), usize> = BTreeMap::new();
    for path in files {
        let name = path.strip_prefix(&dir).unwrap().display().to_string();
        let content = std::fs::read(&path).unwrap();
        let parsed = match parse_csv(&content, &ParseConfig::default()) {
            Ok(parsed) => parsed,
            Err(error) => {
                println!("{name}: REFUSED: {error}");
                continue;
            }
        };
        if parsed.format.as_deref() != Some("ofx") {
            println!("{name}: NOT RECOGNIZED as OFX");
            continue;
        }
        let request = serde_json::from_value(serde_json::json!({
            "timezone": "America/Toronto"
        }))
        .unwrap();
        let interpreted = interpret_statement(&content, request).expect("interprets");
        let value = serde_json::to_value(&interpreted).unwrap();
        let activities = value["activities"].as_array().unwrap();
        assert_eq!(activities.len(), parsed.rows.len(), "{name}: one row each");

        let accounts: std::collections::BTreeSet<&str> =
            parsed.rows.iter().map(|r| r[0].as_str()).collect();
        let field = |key: &str| {
            activities
                .iter()
                .filter(|a| a[key].is_null() || a[key] == "")
                .count()
        };
        let unread_dates = activities
            .iter()
            .filter(|a| !a["date"].as_str().unwrap_or("").ends_with('Z'))
            .count();
        let mut ids: Vec<&str> = activities
            .iter()
            .filter_map(|a| a["sourceRecordId"].as_str())
            .collect();
        let with_id = ids.len();
        ids.sort_unstable();
        ids.dedup();
        let corrections = value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["kind"] == "correction")
            .count();
        println!(
            "{name}: {} accounts, {} rows; no amount {}, no currency {}, unread date {}, \
             with id {with_id} ({} distinct), corrections {corrections}",
            accounts.len(),
            activities.len(),
            field("amount"),
            field("currency"),
            unread_dates,
            ids.len(),
        );
        if std::env::var_os("OFX_SAMPLES_VERBOSE").is_some() {
            for (row, activity) in parsed.rows.iter().zip(activities).take(3) {
                println!(
                    "    {} {:>8} {:<10} {:<12} {} {} | {} | {}",
                    row[1],
                    row[3],
                    row[2],
                    activity["activityType"].as_str().unwrap_or("?"),
                    activity["amount"].as_str().unwrap_or("-"),
                    activity["currency"].as_str().unwrap_or("-"),
                    activity["date"].as_str().unwrap_or("-"),
                    activity["comment"].as_str().unwrap_or("-"),
                );
            }
        }
        for (row, activity) in parsed.rows.iter().zip(activities) {
            let sign = if row[3].trim().starts_with('-') {
                "-"
            } else {
                "+"
            };
            let kind = activity["activityType"].as_str().unwrap_or("?").to_string();
            let statement = if activity["sourceRecordId"]
                .as_str()
                .is_some_and(|id| id.starts_with("ofx:cc:"))
            {
                "cc"
            } else {
                "bank"
            };
            *mapping
                .entry((format!("{statement} {}", row[2].to_uppercase()), sign, kind))
                .or_default() += 1;
        }
    }
    println!("\nTRNTYPE and sign -> activity type:");
    for ((trn_type, sign, kind), count) in mapping {
        println!("  {trn_type:<16} {sign} -> {kind:<12} x{count}");
    }
}
