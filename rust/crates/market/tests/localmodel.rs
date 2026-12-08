//! Endpoint resolution, checksum
//! verification, chat reply parsing and graceful failure. Nothing is
//! downloaded, spawned or requested: `localmodel::hooks` stand in.

use bagholder_market::localmodel::{self, hooks};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

/// The model's state is process-wide, and so are the env pins.
static LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    hooks::clear();
    localmodel::reset_state();
    // nothing in these tests may reach a real server
    hooks::DETECT.with(|h| *h.borrow_mut() = Some(Box::new(|| None)));
    hooks::ENSURE.with(|h| *h.borrow_mut() = Some(Box::new(|| {})));
    g
}


// --- EndpointTest

#[test]
fn test_a_running_endpoint_is_used_and_nothing_is_provisioned() {
    let _g = guard();
    let home = tempfile::tempdir().unwrap();
    localmodel::serve_from(home.path()).unwrap();
    hooks::DETECT.with(|h| *h.borrow_mut() = Some(Box::new(|| Some(("http://127.0.0.1:11434".into(), "llama3.2".into())))));
    let kicked = Rc::new(Cell::new(0));
    let k = kicked.clone();
    hooks::ENSURE.with(|h| *h.borrow_mut() = Some(Box::new(move || k.set(k.get() + 1))));
    assert_eq!(localmodel::endpoint(), "http://127.0.0.1:11434");
    assert_eq!(localmodel::status(), "ready");
    assert_eq!(kicked.get(), 0, "a detected endpoint must not trigger a download");
    localmodel::reset_state();
}

#[test]
fn test_no_endpoint_kicks_provisioning_and_returns_empty() {
    let _g = guard();
    let home = tempfile::tempdir().unwrap();
    localmodel::serve_from(home.path()).unwrap();
    let kicked = Rc::new(Cell::new(0));
    let k = kicked.clone();
    hooks::ENSURE.with(|h| *h.borrow_mut() = Some(Box::new(move || k.set(k.get() + 1))));
    assert_eq!(localmodel::endpoint(), "");
    assert_eq!(kicked.get(), 1, "with nothing running, provisioning is kicked off");
}

#[test]
fn test_until_an_app_names_its_folder_nothing_is_asked_or_started() {
    let _g = guard();
    let probes = Rc::new(Cell::new(0));
    let p = probes.clone();
    hooks::DETECT.with(|h| *h.borrow_mut() = Some(Box::new(move || { p.set(p.get() + 1); None })));
    // no ENSURE stand-in: were provisioning to start, it would run for real
    hooks::ENSURE.with(|h| *h.borrow_mut() = None);
    assert_eq!(localmodel::folder(), None);
    assert_eq!(localmodel::endpoint(), "");
    assert!(!localmodel::available());
    assert!(!localmodel::wait_ready(0.0));
    localmodel::ensure();
    assert_eq!(probes.get(), 0, "no endpoint is probed");
    assert_eq!(localmodel::status(), "off", "nothing is detected, downloaded or started");
}

#[test]
fn test_the_model_folder_is_the_named_home_s_models_folder() {
    let _g = guard();
    let home = tempfile::tempdir().unwrap();
    localmodel::serve_from(home.path()).unwrap();
    assert_eq!(localmodel::folder(), Some(home.path().join("models")));
    localmodel::reset_state();
    assert_eq!(localmodel::folder(), None, "a fresh process has no folder until told");
}

#[test]
fn test_a_test_run_is_refused_the_person_s_own_folder() {
    let _g = guard();
    let real = PathBuf::from(std::env::var("HOME").unwrap()).join(".bagholder-rust");
    assert!(localmodel::serve_from(&real).is_err());
    assert_eq!(localmodel::folder(), None);
}

#[test]
fn test_status_defaults_to_off() {
    let _g = guard();
    assert_eq!(localmodel::status(), "off");
}

// --- VerifyTest

#[test]
fn test_a_file_is_verified_against_the_pinned_sha256() {
    let _g = guard();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("m.llamafile");
    std::fs::write(&p, b"hello world").unwrap();
    let saved = std::env::var("BAGHOLDER_LLAMAFILE_SHA256").ok();
    // sha256("hello world")
    std::env::set_var("BAGHOLDER_LLAMAFILE_SHA256", "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9");
    assert!(localmodel::verified(&p));
    std::env::set_var("BAGHOLDER_LLAMAFILE_SHA256", "0".repeat(64));
    assert!(!localmodel::verified(&p), "a wrong checksum is refused");
    match saved {
        Some(v) => std::env::set_var("BAGHOLDER_LLAMAFILE_SHA256", v),
        None => std::env::remove_var("BAGHOLDER_LLAMAFILE_SHA256"),
    }
}

#[test]
fn test_a_missing_file_is_not_verified() {
    let _g = guard();
    assert!(!localmodel::verified(&PathBuf::from("/no/such/file")));
}

#[test]
fn test_download_refuses_a_host_off_the_allowlist() {
    let _g = guard();
    let saved = std::env::var("BAGHOLDER_LLAMAFILE_URL").ok();
    std::env::set_var("BAGHOLDER_LLAMAFILE_URL", "https://evil.example.com/x.llamafile");
    let dir = tempfile::tempdir().unwrap();
    let got = localmodel::download(&dir.path().join("m"));
    match saved {
        Some(v) => std::env::set_var("BAGHOLDER_LLAMAFILE_URL", v),
        None => std::env::remove_var("BAGHOLDER_LLAMAFILE_URL"),
    }
    assert!(got.is_err());
}

// --- ChatTest

/// No model up is no answer, never an empty one: a document asked about is no
/// emptier for the model being away.
#[test]
fn test_chat_with_no_endpoint_is_no_answer() {
    let _g = guard();
    hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(String::new)));
    hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| panic!("no request without an endpoint"))));
    assert!(localmodel::chat("hi", 90).is_err());
}

#[test]
fn test_chat_parses_an_openai_shaped_reply() {
    let _g = guard();
    hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(|| "http://127.0.0.1:8121".into())));
    let seen = Rc::new(RefCell::new(String::new()));
    let s = seen.clone();
    hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(move |url, _| {
        *s.borrow_mut() = url.to_string();
        Ok(r#"{"choices": [{"message": {"content": "A concise summary."}}]}"#.into())
    })));
    assert_eq!(localmodel::chat("summarize this", 90).unwrap(), "A concise summary.");
    assert_eq!(*seen.borrow(), "http://127.0.0.1:8121/v1/chat/completions");
}

/// A request that fails, runs out of time or answers something unreadable is no
/// answer, said as such; one that answers nothing is an empty answer.
#[test]
fn test_a_failed_request_is_no_answer_and_an_empty_one_is_empty() {
    let _g = guard();
    hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(|| "http://127.0.0.1:8121".into())));
    hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| Err("timed out".into()))));
    assert!(localmodel::chat("x", 90).is_err_and(|e| e.contains("timed out")));
    hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| Ok("<html>Bad gateway</html>".into()))));
    assert!(localmodel::chat("x", 90).is_err());
    hooks::POST.with(|h| *h.borrow_mut() = Some(Box::new(|_, _| Ok(r#"{"choices": [{"message": {"content": null}}]}"#.into()))));
    assert_eq!(localmodel::chat("x", 90).unwrap(), "");
}

// --- WaitReadyTest

fn wait(seconds: f64, available: Vec<bool>, status: &'static str) -> bool {
    hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(String::new)));
    hooks::NO_SLEEP.with(|h| *h.borrow_mut() = true);
    let tries = RefCell::new(available.into_iter());
    let last = Cell::new(false);
    hooks::AVAILABLE.with(|h| *h.borrow_mut() = Some(Box::new(move || {
        // a constant answer is given as one element, repeated
        if let Some(v) = tries.borrow_mut().next() { last.set(v); }
        last.get()
    })));
    hooks::STATUS.with(|h| *h.borrow_mut() = Some(Box::new(move || status)));
    localmodel::wait_ready(seconds)
}

#[test]
fn test_it_waits_for_a_model_that_is_starting() {
    let _g = guard();
    assert!(wait(30.0, vec![false, false, true, true], "starting"));
}

#[test]
fn test_it_waits_while_one_is_being_detected() {
    let _g = guard();
    assert!(wait(30.0, vec![false, true, true], "detecting"));
}

#[test]
fn test_it_does_not_wait_for_a_download() {
    let _g = guard();
    assert!(!wait(30.0, vec![false], "downloading"));
}

#[test]
fn test_it_does_not_wait_when_there_is_nothing_coming() {
    let _g = guard();
    for phase in ["off", "failed"] {
        assert!(!wait(30.0, vec![false], phase), "{}", phase);
    }
}

#[test]
fn test_a_model_already_up_is_not_waited_for_at_all() {
    let _g = guard();
    assert!(wait(30.0, vec![true], "ready"));
}

#[test]
fn test_no_time_to_wait_means_no_wait() {
    let _g = guard();
    assert!(!wait(0.0, vec![false], "starting"));
}

/// The model answers one prompt at a time: two documents read at once reach it
/// one after the other, never side by side, so no request waits behind one given
/// up on. A stand-in server holds each request a fifth of a second and counts how
/// many it holds at once.
#[test]
fn two_reads_at_once_reach_the_model_one_after_the_other() {
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (held, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (h, m) = (held.clone(), most.clone());
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { return };
            let (h, m) = (h.clone(), m.clone());
            std::thread::spawn(move || {
                let now = h.fetch_add(1, Ordering::SeqCst) + 1;
                m.fetch_max(now, Ordering::SeqCst);
                let mut buf = [0u8; 16384];
                let _ = c.read(&mut buf);
                std::thread::sleep(std::time::Duration::from_millis(200));
                let body = r#"{"choices": [{"message": {"content": "A sentence."}}]}"#;
                h.fetch_sub(1, Ordering::SeqCst);
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            });
        }
    });
    let ask = move || {
        hooks::ENDPOINT.with(|h| *h.borrow_mut() = Some(Box::new(move || format!("http://127.0.0.1:{port}"))));
        localmodel::chat("x", 90)
    };
    let (a, b) = (std::thread::spawn(ask), std::thread::spawn(ask));
    assert_eq!(a.join().unwrap().unwrap(), "A sentence.");
    assert_eq!(b.join().unwrap().unwrap(), "A sentence.");
    assert_eq!(most.load(Ordering::SeqCst), 1, "never two at once");
}
