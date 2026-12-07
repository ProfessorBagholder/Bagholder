//! A Canadian listing's SEDAR+ filings, as TMX Money's own quote page lists them
//! (its Filings tab, `getCompanyFilings`), each linked to the document QuoteMedia
//! serves for it.
//!
//! SEDAR+ answers an automated reader with a challenge only a browser running its
//! script passes (Radware, found 2026-12-07), and the app does not get around a
//! site's bot gate. The list TMX publishes is the same SEDAR+ documents, so it is
//! the source: the filer is the listing's TMX form, as its quote is asked, and no
//! name is resolved. TMX lists the TSX's and the TSX Venture's issuers and some
//! funds; it lists nothing for a CSE or Cboe Canada listing, or for Harvest's and
//! Ninepoint's funds, which have no Canadian source here (`SPEC.md`, Disclosures).

use serde::Deserialize;
use serde_json::{json, Value};

use crate::disclosures::{self as d, Enrichment, Fetched, SourceError};
use crate::http::{post_json, FetchError, TMX_HEADERS};
use crate::stored::feeds::{FiledDocument, Regulator};

pub const QUERY: &str = "query getCompanyFilings($symbol: String!, $fromDate: String, $toDate: String, $limit: Int) { filings: getCompanyFilings(symbol: $symbol, fromDate: $fromDate, toDate: $toDate, limit: $limit) { filingDate description name urlToPdf } }";

/// TMX's list answers only within a range of days, so it is asked from this day,
/// before any filing it holds, to the day after today: its newest `limit` come back.
pub const FROM: &str = "2000-01-01";

/// The host whose documents TMX's list links: QuoteMedia's filing service.
pub const DOCUMENT_PREFIX: &str = "https://app.quotemedia.com/data/downloadFiling?";

/// One row of TMX's list, as it answers it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Row {
    #[serde(rename = "filingDate")]
    filing_date: Option<String>,
    description: Option<String>,
    name: Option<String>,
    #[serde(rename = "urlToPdf")]
    url: Option<String>,
}

fn failed(e: FetchError) -> SourceError {
    match e {
        FetchError::Offline => SourceError::Offline,
        e => SourceError::Unavailable(crate::http::describe_failure(&e)),
    }
}

/// A listing's filings, newest first: the newest `limit` TMX lists under its form,
/// to the day after `today`.
pub fn fetch(form: &str, today: &str, limit: usize) -> Fetched<Vec<FiledDocument>> {
    let to = bagholder_model::dates::shift_date(today, 1);
    let payload = json!({
        "operationName": "getCompanyFilings",
        "variables": {"symbol": form, "fromDate": FROM, "toDate": to, "limit": limit},
        "query": QUERY,
    });
    let answer = post_json(crate::tmx::TMX_URL, &payload, &TMX_HEADERS).map_err(failed)?;
    parse(&answer)
}

/// TMX's answer as filed documents, newest first. A row with no document link,
/// or a link that names no QuoteMedia reference, is no document the app can keep
/// or read, and is passed over; an answer that is not the list is the failure.
pub fn parse(answer: &Value) -> Fetched<Vec<FiledDocument>> {
    if let Some(errors) = answer.get("errors").and_then(Value::as_array).filter(|e| !e.is_empty()) {
        let said: Vec<&str> = errors.iter().filter_map(|e| e.get("message").and_then(Value::as_str)).collect();
        return Err(SourceError::Other(format!("TMX's filing list answered an error: {}", said.join("; "))));
    }
    let Some(list) = answer.pointer("/data/filings") else {
        return Err(SourceError::Other("TMX's filing list answered no list".into()));
    };
    // a listing TMX holds no filings for answers null
    if list.is_null() {
        return Ok(vec![]);
    }
    let rows: Vec<Row> = serde_json::from_value(list.clone()).map_err(|e| SourceError::Other(format!("TMX's filing list does not read: {e}")))?;
    let mut out: Vec<FiledDocument> = rows.into_iter().filter_map(document_of).collect();
    out.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(out)
}

/// QuoteMedia's reference for a document, from its link: what names it for good.
pub fn reference(url: &str) -> Option<String> {
    let query = url.strip_prefix(DOCUMENT_PREFIX)?;
    query.split('&').find_map(|p| p.strip_prefix("ref=")).filter(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric())).map(str::to_string)
}

fn document_of(r: Row) -> Option<FiledDocument> {
    let url = r.url.unwrap_or_default();
    let id = reference(&url)?;
    let name = d::clean(&r.name.unwrap_or_default());
    let description = d::clean(&r.description.unwrap_or_default());
    // the document's own name; one TMX files as "Other" is named by what it is
    let form = if name.is_empty() || name.eq_ignore_ascii_case("other") { if description.is_empty() { name } else { description } } else { name };
    let date = r.filing_date.unwrap_or_default();
    Some(FiledDocument {
        id: format!("sedar:qm:{id}"),
        source: Regulator::Sedar,
        category: category(&form).to_string(),
        profile_no: String::new(),
        issuer: String::new(),
        form,
        title: String::new(),
        date_text: date.clone(),
        date,
        size: String::new(),
        url,
    })
}

/// One stored row's document: (bytes, content type). A row whose link is not
/// QuoteMedia's was listed by SEDAR+ itself, whose documents answer an automated
/// reader with a challenge: it is replaced by TMX's list at the listing's next read.
pub fn document(row: &FiledDocument) -> Fetched<(Vec<u8>, String)> {
    if !row.url.starts_with(DOCUMENT_PREFIX) {
        return Err(SourceError::Unavailable("SEDAR+ answers an automated reader with a challenge; the document is read once TMX's list links it".into()));
    }
    let bytes = crate::http::get_bytes(&row.url, &[("User-Agent", crate::http::UA)]).map_err(failed)?;
    let kind = if bytes.starts_with(b"%PDF") { "application/pdf" } else { "text/html" };
    Ok((bytes, kind.to_string()))
}

/// Documents a reading can say something of: the rest are named documents (a
/// consent letter, a certificate) whose own name is the best title they have.
fn worth_reading(typ: &str) -> bool {
    let t = typ.to_lowercase();
    ["news release", "press release", "material change report", "prospectus", "circular", "take-over bid", "annual report", "annual information form"]
        .iter()
        .any(|k| t.contains(k))
}

/// A named document is titled by that name, read for good, so it is never
/// downloaded for a title it already has.
pub fn enrichment(row: &FiledDocument) -> Option<Enrichment> {
    let typ = d::clean(&row.form);
    if typ.is_empty() || worth_reading(&typ) {
        return None;
    }
    Some(Enrichment { subject: typ.chars().take(90).collect(), summary: String::new(), final_: true })
}

/// A document's name in the shared vocabulary.
pub fn category(file: &str) -> &'static str {
    let f = file.to_lowercase();
    let any = |ks: &[&str]| ks.iter().any(|k| f.contains(k));
    if f.contains("news release") || f.contains("press release") {
        return d::NEWS;
    }
    if any(&["md&a", "financial statement", "annual report", "interim", "certification", "52-109", "financial report"]) {
        return d::FINANCIALS;
    }
    if f.contains("material change") {
        return d::EVENTS;
    }
    if any(&["circular", "proxy", "voting results", "meeting", "information circular"]) {
        return d::GOVERNANCE;
    }
    if any(&["prospectus", "offering", "45-106", "exempt distribution", "45-102", "rights offering", "45-108"]) {
        return d::OFFERINGS;
    }
    if any(&["insider", "early warning", "45-101", "issuer bid"]) {
        return d::INSIDER;
    }
    d::OTHER
}

pub fn categorize(row: &FiledDocument) -> String {
    category(&row.form).to_string()
}
