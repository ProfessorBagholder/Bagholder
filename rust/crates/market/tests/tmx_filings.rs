//! TMX's list of a Canadian listing's SEDAR+ filings (`tmx_filings`), read from
//! made-up answers in the shape TMX Money's GraphQL gives them.

use bagholder_market::disclosures::SourceError;
use bagholder_market::tmx_filings::{parse, reference};
use serde_json::json;

fn row(day: &str, description: &str, name: &str, url: Option<&str>) -> serde_json::Value {
    json!({"size": null, "filingDate": day, "description": description, "name": name, "urlToPdf": url, "__typename": "CompanyFiling"})
}

fn link(r: &str) -> String {
    format!("https://app.quotemedia.com/data/downloadFiling?webmasterId=101020&ref={r}&type=PDFC&symbol=ZQX%3ACA&dateFiled=2026-12-07")
}

/// Each row with a QuoteMedia link is a document named by its reference, newest
/// first whatever order TMX answers in; a row TMX files as "Other" is named by
/// what it is, and each falls in the category its name says.
#[test]
fn each_linked_row_is_a_document_named_by_its_reference_newest_first() {
    let answer = json!({"data": {"filings": [
        row("2026-11-13", "Interim MD&A", "MD&A", Some(&link("aa01"))),
        row("2026-12-07", "News releases", "News release", Some(&link("aa03"))),
        row("2026-11-24", "Securities acquisition filings (early warning)", "Other", Some(&link("aa02"))),
    ]}});
    let docs = parse(&answer).unwrap();
    let got: Vec<(&str, &str, &str, &str)> = docs.iter().map(|d| (d.id.as_str(), d.date.as_str(), d.form.as_str(), d.category.as_str())).collect();
    assert_eq!(got, [
        ("sedar:qm:aa03", "2026-12-07", "News release", "News releases"),
        ("sedar:qm:aa02", "2026-11-24", "Securities acquisition filings (early warning)", "Insider & ownership"),
        ("sedar:qm:aa01", "2026-11-13", "MD&A", "Financials"),
    ]);
    assert!(docs.iter().all(|d| d.url.starts_with("https://app.quotemedia.com/") && d.title.is_empty() && d.size.is_empty()));
}

/// A row with no link, or a link that names no reference or another host, is no
/// document the app can keep or read, and is passed over.
#[test]
fn a_row_with_no_readable_link_is_passed_over() {
    let answer = json!({"data": {"filings": [
        row("2026-12-07", "News releases", "News release", None),
        row("2026-12-06", "News releases", "News release", Some("https://app.quotemedia.com/data/downloadFiling?webmasterId=101020&type=PDFC")),
        row("2026-12-05", "News releases", "News release", Some("https://example.com/data/downloadFiling?ref=aa09")),
        row("2026-12-04", "News releases", "News release", Some(&link("aa04"))),
    ]}});
    assert_eq!(parse(&answer).unwrap().iter().map(|d| d.id.clone()).collect::<Vec<_>>(), ["sedar:qm:aa04"]);
    assert_eq!(reference(&link("5a1c00000000000000000007")).as_deref(), Some("5a1c00000000000000000007"));
    assert_eq!(reference("https://app.quotemedia.com/data/downloadFiling?ref=a%20b"), None, "a reference is letters and digits");
}

/// A listing TMX holds no filings for answers null or an empty list: no
/// documents. An answer that names an error, or holds no list, is a failure of
/// the read, never an empty list (the stored rows then stand).
#[test]
fn nothing_listed_is_no_documents_and_an_error_is_a_failure() {
    assert!(parse(&json!({"data": {"filings": null}})).unwrap().is_empty());
    assert!(parse(&json!({"data": {"filings": []}})).unwrap().is_empty());
    assert!(matches!(parse(&json!({"errors": [{"message": "Too many requests"}], "data": null})), Err(SourceError::Other(m)) if m.contains("Too many requests")));
    assert!(matches!(parse(&json!({"data": {}})), Err(SourceError::Other(_))));
}
