//! A local language model the app runs itself, for filing summaries.
//!
//! Resolution order, cheapest first:
//! 1. An endpoint the user already runs -- `BAGHOLDER_LLM_URL`, or Ollama on
//!    its default port. If one answers, it is used and nothing is downloaded.
//! 2. Otherwise the app provisions its own: it downloads a single
//!    self-contained model executable (a llamafile) into the app's home,
//!    verifies it against a pinned SHA-256, and runs it as a background
//!    server. This happens once, lazily, the first time a summary is asked
//!    for; later starts reuse the downloaded file.
//!
//! None of this happens until the app that runs the model says where it keeps
//! its data (`serve_from`, called by the server as it starts): until then the
//! model is off, nothing is probed, downloaded or started, so a test that builds
//! an app on a temporary home never reaches for a model.
//!
//! Everything is best-effort and answers "" rather than failing. The file is
//! fetched over HTTPS from a pinned Hugging Face URL and refused unless its
//! SHA-256 matches the pin, so a tampered or truncated download is never run.

use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Stand-ins, per thread, for what reaches outside the process: the running
/// endpoint probe, provisioning, the chat request and the wait's sleep.
pub mod hooks {
    use std::cell::RefCell;
    pub type Detect = Box<dyn Fn() -> Option<(String, String)>>;
    pub type Ensure = Box<dyn Fn()>;
    pub type Endpoint = Box<dyn Fn() -> String>;
    pub type Chat = Box<dyn Fn(&str, i64) -> String>;
    /// (url, body) -> response text, or Err for a backend error
    pub type Post = Box<dyn Fn(&str, &str) -> Result<String, String>>;
    pub type Available = Box<dyn Fn() -> bool>;
    pub type Status = Box<dyn Fn() -> &'static str>;
    thread_local! {
        pub static DETECT: RefCell<Option<Detect>> = RefCell::new(None);
        pub static ENSURE: RefCell<Option<Ensure>> = RefCell::new(None);
        pub static ENDPOINT: RefCell<Option<Endpoint>> = RefCell::new(None);
        pub static CHAT: RefCell<Option<Chat>> = RefCell::new(None);
        pub static POST: RefCell<Option<Post>> = RefCell::new(None);
        pub static AVAILABLE: RefCell<Option<Available>> = RefCell::new(None);
        pub static STATUS: RefCell<Option<Status>> = RefCell::new(None);
        pub static NO_SLEEP: RefCell<bool> = RefCell::new(false);
    }
    pub fn clear() {
        DETECT.with(|h| *h.borrow_mut() = None);
        ENSURE.with(|h| *h.borrow_mut() = None);
        ENDPOINT.with(|h| *h.borrow_mut() = None);
        CHAT.with(|h| *h.borrow_mut() = None);
        POST.with(|h| *h.borrow_mut() = None);
        AVAILABLE.with(|h| *h.borrow_mut() = None);
        STATUS.with(|h| *h.borrow_mut() = None);
        NO_SLEEP.with(|h| *h.borrow_mut() = false);
    }
}

/// Back to the state a fresh process starts in (nothing detected, off, no folder).
pub fn reset_state() {
    let mut st = state().lock().unwrap();
    st.folder = None;
    st.phase = "off";
    st.detail.clear();
    st.proc = None;
    st.endpoint.clear();
    st.model.clear();
    st.rest = None;
    st.received = 0;
}

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

pub fn llamafile_url() -> String {
    env("BAGHOLDER_LLAMAFILE_URL", "https://huggingface.co/mozilla-ai/gemma-2-2b-it-llamafile/resolve/main/gemma-2-2b-it.Q4_K_M.llamafile")
}

pub fn llamafile_sha256() -> String {
    env("BAGHOLDER_LLAMAFILE_SHA256", "5eae1115b231c9115b260cc2442263db9e84dec99be8610cfe19fac137284217")
}

fn user_llm_url() -> String {
    env("BAGHOLDER_LLM_URL", "").trim_end_matches('/').to_string()
}

fn ollama_url() -> String {
    env("BAGHOLDER_OLLAMA_URL", "http://127.0.0.1:11434").trim_end_matches('/').to_string()
}

fn ollama_model() -> String {
    env("BAGHOLDER_OLLAMA_MODEL", "llama3.2")
}

pub const MANAGED_HOST: &str = "127.0.0.1";

fn managed_port() -> u16 {
    env("BAGHOLDER_LLM_PORT", "8121").parse().unwrap_or(8121)
}

/// A big file over a slow link.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60 * 30);
/// The server loading the model.
pub const START_TIMEOUT: Duration = Duration::from_secs(120);

/// How long one answer is waited for: a bound for a server that hangs, not a
/// guess at how long an answer takes. On a two-core machine the model reads about
/// 2.5 tokens of prompt a second (2026-12-07: 221 tokens in 92 s, 669 in 265 s), so
/// a prompt of `enrich::MAX_TEXT` characters (about 330 tokens) takes some 130 s,
/// and ten minutes covers a machine four times slower; `BAGHOLDER_LLM_CHAT_TIMEOUT`
/// sets another.
pub const CHAT_TIMEOUT_SEC: f64 = 600.0;

fn chat_timeout() -> Duration {
    Duration::from_secs_f64(env("BAGHOLDER_LLM_CHAT_TIMEOUT", "").parse().unwrap_or(CHAT_TIMEOUT_SEC))
}

/// The model answers one prompt at a time, and a request sent beside another only
/// waits behind it (and, given up on, leaves the server working for no one): one
/// is asked at a time.
static CHAT_TURN: Mutex<()> = Mutex::new(());

/// The domains the model is fetched from: Hugging Face's own, and their subdomains,
/// on every hop of the download's redirects (the pinned file answers with a
/// redirect to `us.aws.cdn.hf.co`, observed 2026-10-04). The pinned SHA-256 is what
/// makes the file trusted; this keeps the request from going anywhere else.
const ALLOWED_DOMAINS: [&str; 2] = ["huggingface.co", "hf.co"];

/// Whether `host` is one of `ALLOWED_DOMAINS` or under one.
pub fn allowed_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    ALLOWED_DOMAINS.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// The pinned file's size, as its host states it (`x-linked-size`, 2026-10-04): the
/// most the download may write.
pub fn llamafile_bytes() -> u64 {
    env("BAGHOLDER_LLAMAFILE_BYTES", "1951420702").trim().parse().unwrap_or(0)
}

/// Phases that finish in seconds, unlike a download.
pub const COMING_UP: [&str; 2] = ["detecting", "starting"];

struct State {
    /// Where the model file is kept: the running app's data folder's `models`,
    /// or none while no app has said (the model is then off).
    folder: Option<PathBuf>,
    phase: &'static str,
    detail: String,
    proc: Option<Child>,
    endpoint: String,
    model: String,
    /// After a failure, how long the next attempt waits, and from when.
    rest: Option<(std::time::Instant, Duration)>,
    /// Bytes of the model file written while it downloads.
    received: u64,
}

/// The first rest after a failed provisioning, doubled on each failure after it, up to the most.
pub const REST_FIRST: Duration = Duration::from_secs(30);
pub const REST_MOST: Duration = Duration::from_secs(30 * 60);

/// The rest after a failure, from the one before it.
pub fn next_rest(before: Option<Duration>) -> Duration {
    before.map_or(REST_FIRST, |d| (d * 2).min(REST_MOST))
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { folder: None, phase: "off", detail: String::new(), proc: None, endpoint: String::new(), model: String::new(), rest: None, received: 0 }))
}

/// Turn the model on for the app whose data folder is `home`: the model file is
/// kept in its `models` folder. Called by the server as it starts, once; a test
/// run is refused the person's own folder.
pub fn serve_from(home: &std::path::Path) -> Result<(), String> {
    let home = bagholder_sqlite::guard_home(home)?;
    state().lock().unwrap().folder = Some(home.join("models"));
    Ok(())
}

/// The folder the model file is kept in, or none while the model is off.
pub fn folder() -> Option<PathBuf> {
    state().lock().unwrap().folder.clone()
}

fn llamafile_path(folder: &std::path::Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    Ok(folder.join("summarizer.llamafile"))
}

fn get_ok(url: &str, timeout: Duration) -> bool {
    bagholder_net::client::request("GET", url, &[("User-Agent", "Bagholder")], None, timeout).is_ok()
}

/// A user-run endpoint, if one answers now.
fn detect_running() -> Option<(String, String)> {
    if let Some(r) = hooks::DETECT.with(|h| h.borrow().as_ref().map(|f| f())) {
        return r;
    }
    let user = user_llm_url();
    if !user.is_empty() && get_ok(&format!("{}/v1/models", user), Duration::from_secs(2)) {
        return Some((user, env("BAGHOLDER_LLM_MODEL", "local")));
    }
    let ollama = ollama_url();
    if get_ok(&format!("{}/api/tags", ollama), Duration::from_secs(2)) {
        return Some((ollama, ollama_model()));
    }
    None
}

/// While the model file downloads, the bytes written of the pinned file's size.
pub fn downloading() -> Option<(u64, u64)> {
    let st = state().lock().unwrap();
    (st.phase == "downloading").then(|| (st.received, llamafile_bytes()))
}

/// Off, detecting, downloading, starting, ready, failed.
pub fn status() -> &'static str {
    if let Some(r) = hooks::STATUS.with(|h| h.borrow().as_ref().map(|f| f())) {
        return r;
    }
    let st = state().lock().unwrap();
    if !st.endpoint.is_empty() { "ready" } else { st.phase }
}

pub fn available() -> bool {
    if let Some(r) = hooks::AVAILABLE.with(|h| h.borrow().as_ref().map(|f| f())) {
        return r;
    }
    !endpoint().is_empty()
}

/// Whether a model is up now, as already known: asks nothing and starts nothing,
/// so it can be consulted as often as anyone likes.
pub fn is_ready() -> bool {
    if let Some(r) = hooks::AVAILABLE.with(|h| h.borrow().as_ref().map(|f| f())) {
        return r;
    }
    !state().lock().unwrap().endpoint.is_empty()
}

/// Wait at most `seconds` for a model that is coming
/// up right now. A download is never waited for.
pub fn wait_ready(seconds: f64) -> bool {
    endpoint();
    let deadline = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    while Instant::now() < deadline {
        if available() {
            return true;
        }
        if !COMING_UP.contains(&status()) {
            return false;
        }
        if !hooks::NO_SLEEP.with(|h| *h.borrow()) {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    available()
}

/// The base URL of a working local model, or "" if none
/// is up yet. Never blocks on a download.
pub fn endpoint() -> String {
    if let Some(r) = hooks::ENDPOINT.with(|h| h.borrow().as_ref().map(|f| f())) {
        return r;
    }
    {
        let st = state().lock().unwrap();
        if !st.endpoint.is_empty() {
            return st.endpoint.clone();
        }
        // off until an app has said where it keeps its data; while an attempt is under
        // way or resting, nothing is asked: a caller checking many times a second never
        // probes a server once per check
        if st.folder.is_none() || !may_try(&st) {
            return String::new();
        }
    }
    if let Some((url, model)) = detect_running() {
        let mut st = state().lock().unwrap();
        st.endpoint = url.clone();
        st.model = model;
        st.phase = "ready";
        st.rest = None;
        drop(st);
        changed();
        return url;
    }
    ensure();
    String::new()
}

/// Whether a new attempt may start now: none is under way, and a failed one
/// has had its rest (a download that cannot reach its host is not asked for
/// twice a second).
fn may_try(st: &State) -> bool {
    if ["detecting", "downloading", "starting"].contains(&st.phase) {
        return false;
    }
    st.rest.map_or(true, |(since, rest)| since.elapsed() >= rest)
}

/// Start provisioning if it is not already under way.
pub fn ensure() {
    if hooks::ENSURE.with(|h| h.borrow().as_ref().map(|f| f()).is_some()) {
        return;
    }
    {
        let mut st = state().lock().unwrap();
        if st.folder.is_none() || !st.endpoint.is_empty() || !may_try(&st) {
            return;
        }
        st.phase = "detecting";
    }
    // no thread to provision on: the attempt failed, and it is said so rather than
    // left detecting for ever
    if let Err(e) = std::thread::Builder::new().name("bagholder-localmodel".into()).spawn(provision) {
        set("failed", &format!("could not start: {e}"));
    }
}

static ON_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Called whenever the model's phase changes (coming up, ready, failed): how whoever
/// waits for a model learns of it without asking again and again. Set once, at start.
pub fn on_change(f: impl Fn() + Send + Sync + 'static) {
    #[expect(clippy::let_underscore_must_use, reason = "set once at start; a second app in the same process, as the tests make, keeps the first one's listener")]
    let _ = ON_CHANGE.set(Box::new(f));
}

fn changed() {
    if let Some(f) = ON_CHANGE.get() {
        f();
    }
}

fn set(phase: &'static str, detail: &str) {
    {
        let mut st = state().lock().unwrap();
        st.phase = phase;
        st.detail = detail.to_string();
        match phase {
            "failed" => st.rest = Some((std::time::Instant::now(), next_rest(st.rest.map(|(_, d)| d)))),
            "ready" => st.rest = None,
            _ => {}
        }
    }
    changed();
}

fn provision() {
    if let Some((url, model)) = detect_running() {
        let mut st = state().lock().unwrap();
        st.endpoint = url;
        st.model = model;
        st.phase = "ready";
        st.rest = None;
        drop(st);
        changed();
        return;
    }
    let Some(folder) = folder() else {
        set("off", "");
        return;
    };
    let path = match llamafile_path(&folder) {
        Ok(p) => p,
        Err(e) => {
            set("failed", &format!("the models folder could not be made: {e}"));
            return;
        }
    };
    if !verified(&path) {
        state().lock().unwrap().received = 0;
        set("downloading", "");
        if let Err(e) = download(&path) {
            set("failed", &format!("download failed: {e}"));
            return;
        }
    }
    if !verified(&path) {
        // the file that did not match is not kept to be run; one that cannot be
        // removed is said beside the mismatch
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => set("failed", &format!("checksum mismatch, and the file could not be removed: {e}")),
            _ => set("failed", "checksum mismatch"),
        }
        return;
    }
    set("starting", "");
    let started = spawn(&path);
    if started && wait_started() {
        let mut st = state().lock().unwrap();
        st.endpoint = format!("http://{}:{}", MANAGED_HOST, managed_port());
        st.model = "local".into();
        st.phase = "ready";
        st.rest = None;
        drop(st);
        changed();
    } else {
        // one that came up and never answered is stopped: left running, it holds the
        // port for good, and the next attempt's fails in turn
        if started {
            shutdown();
        }
        set("failed", "server did not start");
    }
}

pub fn verified(path: &PathBuf) -> bool {
    let pin = llamafile_sha256();
    if !path.exists() || pin.is_empty() {
        return false;
    }
    let mut f = match std::fs::File::open(path) { Ok(f) => f, Err(_) => return false };
    let mut h = openssl::sha::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let hex: String = h.finish().iter().map(|b| format!("{:02x}", b)).collect();
    hex == pin.to_lowercase()
}

/// How far the download has come, kept for `downloading` and told when the whole
/// percent of `size` moves.
fn told(size: u64) -> impl FnMut(u64) -> bool {
    let mut said: Option<u64> = None;
    move |written: u64| {
        let pct = written * 100 / size.max(1);
        if said != Some(pct) {
            said = Some(pct);
            state().lock().unwrap().received = written;
            changed();
        }
        true
    }
}

/// The model file fetched from its pinned host and made runnable, or why not.
pub fn download(path: &PathBuf) -> Result<(), String> {
    let url = llamafile_url();
    let host = url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").split(':').next().unwrap_or("").to_string();
    if !allowed_host(&host) {
        return Err(format!("{host} is not a host the model is fetched from"));
    }
    let tmp = path.with_extension("part");
    let size = llamafile_bytes();
    let mut progress = told(size);
    // streamed to disk as it arrives, never held in memory, no larger than the pinned file
    let got = std::fs::File::create(&tmp)
        .map_err(|e| e.to_string())
        .and_then(|mut f| bagholder_net::client::download(&url, &[("User-Agent", "Bagholder")], DOWNLOAD_TIMEOUT, &mut f, size, &allowed_host, &mut progress).map_err(|e| e.to_string()))
        .and_then(|_| std::fs::rename(&tmp, path).map_err(|e| e.to_string()));
    if let Err(e) = got {
        // a part never written is nothing to remove
        return match std::fs::remove_file(&tmp) {
            Err(r) if r.kind() != std::io::ErrorKind::NotFound => Err(format!("{e}; the partial file could not be removed: {r}")),
            _ => Err(e),
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(path).map_err(|e| format!("the model file could not be read: {e}"))?.permissions();
        perm.set_mode(perm.mode() | 0o110);
        std::fs::set_permissions(path, perm).map_err(|e| format!("the model file could not be made runnable: {e}"))?;
    }
    // a downloaded executable is quarantined on macOS; clear it so it can run (a
    // file with no quarantine to clear is fine: only xattr not running is a failure)
    if cfg!(target_os = "macos") {
        Command::new("xattr").args(["-d", "com.apple.quarantine"]).arg(path).output().map_err(|e| format!("xattr could not be run: {e}"))?;
    }
    Ok(())
}

fn spawn(path: &PathBuf) -> bool {
    let port = managed_port().to_string();
    let direct = Command::new(path)
        .args(["--server", "--nobrowser", "--host", MANAGED_HOST, "--port", &port, "-ngl", "0", "--log-disable"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let child = match direct {
        Ok(c) => c,
        // some hosts must run the APE via a shell
        Err(_) => match Command::new("sh")
            .arg(path)
            .args(["--server", "--nobrowser", "--host", MANAGED_HOST, "--port", &port, "--log-disable"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return false,
        },
    };
    state().lock().unwrap().proc = Some(child);
    true
}

fn wait_started() -> bool {
    let base = format!("http://{}:{}", MANAGED_HOST, managed_port());
    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        {
            let mut st = state().lock().unwrap();
            if let Some(p) = st.proc.as_mut() {
                match p.try_wait() {
                    Ok(None) => {}
                    // exited, or its state cannot be read: it is not starting
                    Ok(Some(_)) | Err(_) => return false,
                }
            }
        }
        if get_ok(&format!("{}/health", base), Duration::from_secs(2)) || get_ok(&format!("{}/v1/models", base), Duration::from_secs(2)) {
            return true;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    false
}

/// Stop the model server this app started.
pub fn shutdown() {
    let proc = state().lock().unwrap().proc.take();
    if let Some(mut p) = proc {
        match p.try_wait() {
            // exited already: nothing to stop
            Ok(Some(_)) => {}
            // running, or its state cannot be read: it is stopped either way
            Ok(None) | Err(_) => {
                #[expect(clippy::let_underscore_must_use, reason = "it may have exited since it was asked; the app is stopping either way")]
                let _ = p.kill();
                #[expect(clippy::let_underscore_must_use, reason = "reaping the process stopped; its status answers nothing")]
                let _ = p.wait();
            }
        }
    }
}

/// One completion from the local model over the OpenAI-compatible API both
/// Ollama and llamafile speak: what it answered ("" where it answered nothing),
/// or why it gave no answer -- none up to ask, or a request that failed, timed out
/// or answered something unreadable. A failure is never an empty answer: the
/// document asked about is no emptier for the model being away.
pub fn chat(prompt: &str, max_tokens: i64) -> Result<String, String> {
    if let Some(r) = hooks::CHAT.with(|h| h.borrow().as_ref().map(|f| f(prompt, max_tokens))) {
        return Ok(r);
    }
    let base = endpoint();
    if base.is_empty() {
        return Err("no local model is up".into());
    }
    let model = { let m = state().lock().unwrap().model.clone(); if m.is_empty() { "local".to_string() } else { m } };
    let body = json!({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.1,
        "max_tokens": max_tokens,
        // a model that ends its turn with a marker of its own: cut there, so no
        // marker reaches a title, which has no sentence for the trim to find
        "stop": ["<end_of_turn>", "<|eot_id|>", "</s>"],
        "stream": false,
    });
    let text = serde_json::to_string(&body).expect("a JSON value always serializes");
    let url = format!("{}/v1/chat/completions", base);
    let _turn = CHAT_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let got = match hooks::POST.with(|h| h.borrow().as_ref().map(|f| f(&url, &text))) {
        Some(r) => r,
        None => bagholder_net::client::request("POST", &url, &[("Content-Type", "application/json")], Some(text.as_bytes()), chat_timeout())
            .map(|r| r.text())
            .map_err(|e| e.to_string()),
    };
    let body = got.map_err(|e| format!("the local model did not answer: {e}"))?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("the local model's answer does not read: {e}"))?;
    let content = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"));
    Ok(match content {
        Some(Value::String(s)) => bagholder_model::textrules::trim_space(s).to_string(),
        Some(Value::Null) | None => String::new(),
        Some(other) => bagholder_model::textrules::trim_space(&bagholder_model::value::s(Some(other))).to_string(),
    })
}

#[cfg(test)]
mod rest_tests {
    use super::*;

    /// The model's state is process-wide; these tests take turns with it.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn a_failed_attempt_rests_thirty_seconds_then_twice_as_long_each_time_up_to_half_an_hour() {
        assert_eq!(next_rest(None), Duration::from_secs(30));
        assert_eq!(next_rest(Some(Duration::from_secs(30))), Duration::from_secs(60));
        assert_eq!(next_rest(Some(Duration::from_secs(20 * 60))), REST_MOST);
        assert_eq!(next_rest(Some(REST_MOST)), REST_MOST);
    }

    /// While the file downloads, how far it has come is there to show, moved at each
    /// whole percent; once it has, nothing is.
    #[test]
    fn a_download_says_how_far_it_has_come_by_the_whole_percent() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_state();
        assert_eq!(downloading(), None);
        set("downloading", "");
        let size = llamafile_bytes();
        let mut progress = told(size);
        assert_eq!(downloading(), Some((0, size)));
        let at = (size * 34).div_ceil(100); // the first byte of the 34th percent
        progress(at);
        assert_eq!(downloading(), Some((at, size)));
        progress(at + 1); // the same percent: not told again
        assert_eq!(downloading(), Some((at, size)));
        progress(size);
        assert_eq!(downloading(), Some((size, size)));
        set("starting", "");
        assert_eq!(downloading(), None);
        reset_state();
    }

    #[test]
    fn a_failure_is_not_tried_again_while_it_rests() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_state();
        set("failed", "download failed");
        ensure();
        assert_eq!(status(), "failed", "resting: nothing started");
        let st = state().lock().unwrap();
        assert_eq!(st.rest.map(|(_, d)| d), Some(REST_FIRST));
        drop(st);
        reset_state();
    }

    #[test]
    fn nothing_is_probed_while_an_attempt_is_under_way_or_resting() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let probes = std::rc::Rc::new(std::cell::Cell::new(0));
        let p = probes.clone();
        hooks::DETECT.with(|h| *h.borrow_mut() = Some(Box::new(move || { p.set(p.get() + 1); None })));
        hooks::ENSURE.with(|h| *h.borrow_mut() = Some(Box::new(|| {})));
        for phase in ["detecting", "downloading", "starting", "failed"] {
            reset_state();
            set(phase, "");
            for _ in 0..100 {
                assert_eq!(endpoint(), "");
            }
        }
        assert_eq!(probes.get(), 0, "a check during an attempt or its rest asks no server");
        reset_state();
        // on, as a running server turns it on (nothing is written there: the probe answers none)
        state().lock().unwrap().folder = Some(std::env::temp_dir().join("bagholder-localmodel-test"));
        assert_eq!(endpoint(), "");
        assert_eq!(probes.get(), 1, "with nothing under way, one check probes once");
        hooks::clear();
        reset_state();
    }
}

#[cfg(test)]
mod host_tests {
    #[test]
    fn the_model_is_fetched_only_from_hugging_faces_own_domains_on_every_hop() {
        // the pinned file's own host, and the CDN it redirects to (observed 2026-10-04)
        for ok in ["huggingface.co", "us.aws.cdn.hf.co", "cas-bridge.xethub.hf.co", "cdn-lfs.huggingface.co"] {
            assert!(super::allowed_host(ok), "{ok}");
        }
        for no in ["evil.co", "huggingface.co.evil.com", "nothf.co", "hf.com"] {
            assert!(!super::allowed_host(no), "{no}");
        }
        assert_eq!(super::llamafile_bytes(), 1_951_420_702);
    }
}
