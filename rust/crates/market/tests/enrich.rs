//! Subject extraction from PDF metadata, text
//! extraction, and the graceful behaviour when the local model is absent. The
//! model is stood in for through `localmodel::hooks`; no network, no subprocess.

use bagholder_market::{enrich, localmodel};

fn no_pdf() {
    // never shell out to a PDF engine during tests
    std::env::set_var("BAGHOLDER_NO_PDF", "1");
}

fn pdf_with_title(title: &[u8]) -> Vec<u8> {
    let mut v = b"%PDF-1.7\n1 0 obj<< /Title (".to_vec();
    v.extend_from_slice(title);
    v.extend_from_slice(b") >>\nendobj\n%%EOF");
    v
}

fn set_chat(f: impl Fn(&str, i64) -> String + 'static) {
    localmodel::hooks::CHAT.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|c| *c as char).collect()
}

// --- SubjectTest

#[test]
fn test_a_word_authored_title_reduces_to_its_subject() {
    let data = pdf_with_title(b"Microsoft Word - CHARBONE - Closing 2nd Drawdown PR_FINAL_EN_2026-09-04_v6");
    assert_eq!(enrich::extract_pdf_subject(&data), "CHARBONE - Closing 2nd Drawdown");
}

#[test]
fn test_language_version_and_date_tails_are_stripped() {
    assert_eq!(enrich::clean_subject("Q3 2026 Results PR EN v3"), "Q3 2026 Results");
    assert_eq!(enrich::clean_subject("Prospectus Supplement No 3 FINAL"), "Prospectus Supplement No 3");
}

#[test]
fn test_a_generic_or_empty_title_yields_no_subject() {
    assert_eq!(enrich::extract_pdf_subject(&pdf_with_title(b"News release")), "");
    assert_eq!(enrich::extract_pdf_subject(&pdf_with_title(b"Document")), "");
    assert_eq!(enrich::extract_pdf_subject(b"%PDF-1.7 no title here"), "");
}

#[test]
fn test_a_utf16_hex_title_is_decoded() {
    let hex: String = "Financing Update".chars().map(|c| format!("{:04x}", c as u32)).collect();
    let mut data = b"%PDF-1.7\n1 0 obj<< /Title <feff".to_vec();
    data.extend_from_slice(hex.as_bytes());
    data.extend_from_slice(b"> >>\nendobj");
    assert_eq!(enrich::extract_pdf_subject(&data), "Financing Update");
}

#[test]
fn test_a_title_of_bytes_that_merely_decoded_is_no_title() {
    let binary: &[u8] = b"\\022\x8a\xf0,0\x91\x9f\xbfO\xf9\xff\xaf\xe2U\xc0<w\xb0\\027\xb3c\xab\\)Q\xb1\xba \x9cO\xb4.\xb4\xf9 xBtu\x83\xe5\\f!";
    assert_eq!(enrich::extract_pdf_subject(&pdf_with_title(binary)), "");
    assert!(!enrich::readable(&latin1(binary)));
}

#[test]
fn test_what_reads_as_a_title_and_what_does_not() {
    for good in ["CHARBONE - Closing 2nd Drawdown", "D\u{e9}claration de placement avec dispense 45-106F1",
                 "Q3 2026 Interim Financial Statements", "Form 45-106F1 Report of Exempt Distribution"] {
        assert!(enrich::readable(good), "{}", good);
    }
    for bad in ["2026-09-04", "\u{b1}\u{ba}\u{b4}\u{ab}\u{b9}\u{b2}", "", "   ", "\x0c\x12 Report", "45-106"] {
        assert!(!enrich::readable(bad), "{:?}", bad);
    }
}

#[test]
fn test_an_unreadable_title_falls_back_to_the_model() {
    no_pdf();
    set_chat(|prompt, _| if prompt.contains("Title:") { "Report of exempt distribution in Canada".into() } else { "It reports a distribution.".into() });
    enrich::hooks::DOCUMENT_TEXT.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| "A report of exempt distribution.".to_string())));
    let data = pdf_with_title(b"\x8a\xf0,0\x91\x9f\xbfO\xf9\xff\xaf\xe2U\xc0<w\xb0");
    let out = enrich::enrich_document("sedar", &data, "application/pdf").unwrap();
    assert_eq!(out.subject, "Report of exempt distribution in Canada");
}

#[test]
fn test_non_pdf_bytes_have_no_pdf_subject() {
    assert_eq!(enrich::extract_pdf_subject(b"<html>...</html>"), "");
}

// --- TextTest

#[test]
fn test_html_text_drops_scripts_and_tags() {
    let html = b"<html><head><style>.x{}</style></head><body><h1>Results</h1><script>x()</script><p>Net income up 20%</p></body></html>";
    assert_eq!(enrich::html_text(html), "Results Net income up 20%");
}

#[test]
fn test_pdf_text_is_empty_when_no_engine() {
    no_pdf();
    assert_eq!(enrich::pdf_text(b"%PDF-1.7 ..."), "");
}

#[test]
fn test_document_text_routes_by_type() {
    assert_eq!(enrich::document_text(b"<p>hello there</p>", "text/html"), "hello there");
}

// --- SummaryTest

#[test]
fn test_no_model_means_no_summary() {
    set_chat(|_, _| String::new());
    assert_eq!(enrich::summarize("Some filing text").unwrap(), "");
}

#[test]
fn test_summary_of_empty_text_is_empty() {
    set_chat(|_, _| panic!("must not ask the model"));
    assert_eq!(enrich::summarize("").unwrap(), "");
}

#[test]
fn test_summary_is_kept_to_one_sentence() {
    set_chat(|_, _| "It announces a private placement. Extra sentence.".into());
    assert_eq!(enrich::summarize("text").unwrap(), "It announces a private placement.");
}

#[test]
fn test_summary_strips_chat_template_tokens() {
    set_chat(|_, _| "It announces a private placement.<|eot_id|>".into());
    assert_eq!(enrich::summarize("text").unwrap(), "It announces a private placement.");
}

#[test]
fn test_title_strips_a_chatty_preamble_and_markdown() {
    set_chat(|_, _| "Sure, here is the title: **Closing of $1.5M Drawdown**".into());
    assert_eq!(enrich::title_from_model("some filing text").unwrap(), "Closing of $1.5M Drawdown");
}

#[test]
fn test_title_rejects_a_bare_form_code_or_echo() {
    set_chat(|_, _| "Schedule 13G".into());
    assert_eq!(enrich::title_from_model("text").unwrap(), "");
    set_chat(|_, _| "Here is a title for the filing".into());
    assert_eq!(enrich::title_from_model("text").unwrap(), "");
}

#[test]
fn test_no_model_means_no_title() {
    set_chat(|_, _| String::new());
    assert_eq!(enrich::title_from_model("text").unwrap(), "");
}

#[test]
fn test_enrich_document_titles_from_the_model_when_there_is_no_pdf_subject() {
    set_chat(|prompt, _| if prompt.contains("Title:") { "Q2 2026 MD&A and interim financial statements".into() } else { "It reports Q2 2026 results.".into() });
    let info = enrich::enrich_document("SEC", b"<html><body>Management discussion...</body></html>", "text/html").unwrap();
    assert_eq!(info.subject, "Q2 2026 MD&A and interim financial statements");
    assert_eq!(info.summary, "It reports Q2 2026 results.");
}

#[test]
fn test_enrich_document_gives_subject_without_a_model() {
    no_pdf();
    set_chat(|_, _| String::new());
    let info = enrich::enrich_document("SEDAR+", &pdf_with_title(b"Microsoft Word - Acme Announces Buyback EN"), "application/pdf").unwrap();
    assert_eq!(info.subject, "Acme Announces Buyback");
    assert_eq!(info.summary, "");
}

// --- SentenceTest

#[test]
fn test_a_company_suffix_does_not_end_the_sentence() {
    for opening in ["Quantum eMotion Corp.", "Aegis Critical Energy Defence Corp.", "Shopify Inc.", "High Tide Ltd.", "Brookfield Co.", "Barrick PLC"] {
        let line = format!("{} announces a commercial order for seven units in the United States.", opening);
        assert_eq!(enrich::first_sentence(&line), line, "{}", opening);
    }
}

#[test]
fn test_an_initial_or_an_abbreviation_does_not_end_it_either() {
    for line in ["U.S. regulators approved the base shelf prospectus.",
                 "Dr. Chen was appointed chief scientist of the company.",
                 "No. 4 of the schedule lists the securities offered.",
                 "J. Smith resigned from the board of directors."] {
        assert_eq!(enrich::first_sentence(line), line, "{}", line);
    }
}

#[test]
fn test_a_real_second_sentence_is_dropped() {
    assert_eq!(enrich::first_sentence("The company files Q1 statements. It also names a director."), "The company files Q1 statements.");
    assert_eq!(enrich::first_sentence("Is the prospectus final? The company says yes."), "Is the prospectus final?");
}

#[test]
fn test_a_stop_followed_by_more_of_the_same_sentence_is_not_an_ending() {
    let line = "The filing lists exhibits 1.2 and 3. and describes the securities offered.";
    assert_eq!(enrich::first_sentence(line), line);
}

#[test]
fn test_an_answer_with_no_stop_at_all_survives_whole() {
    assert_eq!(enrich::first_sentence("Quantum eMotion Corp files its interim statements"), "Quantum eMotion Corp files its interim statements");
    assert_eq!(enrich::first_sentence(""), "");
}

#[test]
fn test_the_summary_keeps_the_whole_sentence_rather_than_the_name_alone() {
    let said = "Quantum eMotion Corp. announces its participation as a sponsor of the AI for Good Global Summit.";
    set_chat(move |_, _| said.to_string());
    assert_eq!(enrich::summarize("the filing's text").unwrap(), said);
}

#[test]
fn test_a_bare_name_is_still_no_summary() {
    set_chat(|_, _| "Quantum eMotion Corp.".into());
    assert_eq!(enrich::summarize("the filing's text").unwrap(), "");
}

// --- the form's own name --------------------------------------------------------

#[test]
fn test_a_form_is_named_by_its_code() {
    use bagholder_market::formnames::title_of;
    assert_eq!(title_of("4").unwrap(), "Form 4: Statement of changes in beneficial ownership");
    assert_eq!(title_of("144").unwrap(), "Form 144: Notice of proposed sale of securities");
    assert_eq!(title_of("424B5").unwrap(), "Form 424B5: Prospectus");
    assert_eq!(title_of("S-1/A").unwrap(), "Form S-1: Registration statement (amended)");
    assert_eq!(title_of("DEF 14A").unwrap(), "Form DEF 14A: Proxy statement");
    assert!(title_of("8-K").is_none(), "a current report is named by its items");
    assert!(title_of("45-106F1").is_none(), "not one of the SEC's own codes");
}

#[test]
fn test_a_current_report_is_named_by_its_items() {
    use bagholder_market::formnames::items_title;
    let one = "Item 2.02 Results of Operations and Financial Condition. Item 9.01 Financial Statements and Exhibits.";
    assert_eq!(items_title("8-K", one).unwrap(), "Form 8-K: Results of operations and financial condition");
    let two = "Item 5.02 Departure of Directors. Item 7.01 Regulation FD Disclosure. Item 9.01 Exhibits.";
    assert_eq!(
        items_title("8-K", two).unwrap(),
        "Form 8-K: Departure or election of directors or officers and Regulation FD disclosure"
    );
    let many = "Item 1.01. Item 2.01. Item 3.02. Item 8.01.";
    assert_eq!(items_title("8-K", many).unwrap(), "Form 8-K: Entry into a material agreement and 3 other items");
    assert!(items_title("8-K", "no items here").is_none());
    assert!(items_title("8-K", "Item 9.01 Financial Statements and Exhibits").is_none(), "every report has exhibits");
}

#[test]
fn test_a_summary_does_not_restate_the_form() {
    use bagholder_market::enrich::strip_preamble;
    assert_eq!(
        strip_preamble("This Form 8-K reports on the resale of shares by the Department of Commerce."),
        "Resale of shares by the Department of Commerce."
    );
    assert_eq!(
        strip_preamble("This filing contains a proposed sale of Class A common stock by Yao Huiwen."),
        "A proposed sale of Class A common stock by Yao Huiwen."
    );
    assert_eq!(
        strip_preamble("This news release announces a bought deal offering of 10,350,000 units."),
        "A bought deal offering of 10,350,000 units."
    );
    // a sentence that is nothing but the restatement keeps what it had
    assert_eq!(strip_preamble("This filing contains"), "This filing contains");
    // and one that never restated it is untouched
    assert_eq!(strip_preamble("Quarterly results for the third quarter."), "Quarterly results for the third quarter.");
}

// --- a reading that could not be made

/// A document with no text in it is read for good, decided from its own text,
/// with no model asked: there is nothing for one to find, now or later.
#[test]
fn a_document_with_no_text_is_read_for_good_with_no_model_asked() {
    set_chat(|_, _| panic!("must not ask the model"));
    enrich::hooks::DOCUMENT_TEXT.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| "   ".to_string())));
    let out = enrich::enrich_document("SEC", b"<html><body><img src='release.png'></body></html>", "text/html").unwrap();
    enrich::hooks::DOCUMENT_TEXT.with(|h| *h.borrow_mut() = None);
    assert!(out.final_ && out.summary.is_empty());
}

/// A model that gives no answer (none up, a request that failed or ran out of
/// time) makes no reading of a document with text: the failure is said, never an
/// empty title and sentence a reader would take for a document with nothing in it.
#[test]
fn a_model_that_gives_no_answer_makes_no_reading() {
    localmodel::hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(|| "http://127.0.0.1:8121".into())));
    localmodel::hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| Err("timed out".into()))));
    let got = enrich::enrich_document("SEC", b"<html><body>Acme announces a private placement of units.</body></html>", "text/html");
    localmodel::hooks::POST.with(|h| *h.borrow_mut() = None);
    localmodel::hooks::ENDPOINT.with(|h| *h.borrow_mut() = None);
    assert!(got.is_err_and(|e| e.contains("timed out")));
    assert!(enrich::summarize("Acme announces a private placement.").is_err(), "no model up is no answer either");
}

/// The model reads at most `MAX_TEXT` characters of a document (1,200: a release's
/// headline, dateline and lede), for the sentence and for the title alike.
#[test]
fn the_model_reads_at_most_the_first_twelve_hundred_characters() {
    assert_eq!(enrich::MAX_TEXT, 1200);
    let text: String = (0..5000).map(|i| if i < 1200 { '\u{a7}' } else { '\u{a4}' }).collect();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s = seen.clone();
    set_chat(move |prompt, _| {
        s.borrow_mut().push(prompt.to_string());
        String::new()
    });
    enrich::summarize(&text).unwrap();
    enrich::title_from_model(&text).unwrap();
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|p| p.matches('\u{a7}').count() == 1200 && !p.contains('\u{a4}')), "only the first 1,200 characters");
}
