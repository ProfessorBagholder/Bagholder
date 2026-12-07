//! Status, protocol, port, update
//! check, history endpoint, versions, tiles, watchlist and in-app update
//! (the parts reachable without a network or a child process).
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;

use crate::app;
use crate::tests_common::{app, app_ref};
use crate::update;

/// The shared app.
fn guard() -> std::sync::MutexGuard<'static, ()> {
    crate::tests_common::guard()
}

/// A fresh market cache of its own, in a temporary home.
struct Db {
    dir: PathBuf,
    conn: Connection,
}

impl Drop for Db {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn db() -> Db {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("bh-misc-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(crate::figures::CACHE_FILE);
    bagholder_sources::cache::MarketCache::open(&path, app::APP_VERSION, bagholder_core::jiff::Timestamp::now()).unwrap();
    let conn = Connection::open(&path).unwrap();
    Db { dir, conn }
}

/// A listing's news, as a read stores it.
fn news(conn: &Connection, symbol: &str, headline: &str) {
    let item = NewsItem { id: format!("tmx:{headline}"), headline: headline.into(), source: "Business Wire".into(), url: String::new(), published_at: "2026-09-15T13:00:00Z".into(), summary: String::new(), kind: bagholder_market::stored::feeds::NewsKind::Release, via: Feed::Tmx };
    bagholder_market::stored::feeds::replace_news(conn, &bagholder_core::ListingKey::on(symbol, "TSX").unwrap(), "TSX", &[item], &app::now_iso()).unwrap();
}

// ---------------------------------------------------------------------------
// StoreTest
// ---------------------------------------------------------------------------

#[test]
fn test_status_carries_the_data_version_so_the_page_can_reload() {
    let _g = guard();
    let conn = app_ref().cache().unwrap();
    let v0 = crate::status::answer(&app()).data_version.unwrap();
    assert!(!v0.is_empty());
    news(&conn, "VERSQ", &format!("A release at {}", app::now_unix()));
    let v1 = crate::status::answer(&app()).data_version.unwrap();
    assert_ne!(v0, v1, "a news row stored moves the version");
    conn.execute("DELETE FROM news WHERE listing = 'VERSQ@XTSE'", []).unwrap();
    assert_ne!(v1, crate::status::answer(&app()).data_version.unwrap(), "and one removed");
}

/// The clock cannot be stood in for here: the version is checked to carry
/// today's local date, which is what makes it change at midnight.
#[test]
fn test_status_version_changes_with_the_date_so_the_page_refetches_at_midnight() {
    let _g = guard();
    let v = crate::status::answer(&app()).data_version.unwrap();
    assert!(v.ends_with(&format!("|{}", bagholder_model::clock::today_local())), "{}", v);
}

#[test]
fn test_page_and_server_agree_on_the_protocol_stamp() {
    let _g = guard();
    let page = std::fs::read_to_string(app().root.join("web/src/lib/protocol.ts")).unwrap();
    let m = regex::Regex::new(r"export const PROTOCOL = '([^']+)'").unwrap().captures(&page).expect("PROTOCOL on the page");
    assert_eq!(&m[1], app::PROTOCOL);
    assert_eq!(crate::status::status(&app()).protocol, app::PROTOCOL);
}

#[test]
fn test_port_can_be_chosen_for_a_second_instance() {
    let _g = guard();
    let saved = std::env::var("BAGHOLDER_PORT").ok();
    std::env::set_var("BAGHOLDER_PORT", "8799");
    assert_eq!(crate::port_choices().unwrap(), vec![8799]);
    std::env::set_var("BAGHOLDER_PORT", "80");
    assert!(crate::port_choices().is_err(), "a privileged or nonsense port is refused, never swapped for the app's range");
    std::env::remove_var("BAGHOLDER_PORT");
    assert_eq!(crate::port_choices().unwrap(), crate::PORTS.to_vec());
    if let Some(p) = saved {
        std::env::set_var("BAGHOLDER_PORT", p);
    }
}

/// GitHub answers through `update::FAKE_RELEASE`; notifications are recorded,
/// and no browser is subscribed to be sent them. Put back what it touched.
struct UpdateFakes;

impl UpdateFakes {
    fn new(answer: Option<update::GithubRelease>) -> Self {
        *update::FAKE_RELEASE.lock().unwrap() = Some((0, answer));
        UpdateFakes
    }
    fn answer(&self, answer: Option<update::GithubRelease>) {
        *update::FAKE_RELEASE.lock().unwrap() = Some((0, answer));
    }
    fn calls(&self) -> usize {
        update::FAKE_RELEASE.lock().unwrap().as_ref().map(|x| x.0).unwrap_or(0)
    }
}

impl Drop for UpdateFakes {
    fn drop(&mut self) {
        *update::FAKE_RELEASE.lock().unwrap() = None;
        if let Ok(c) = app_ref().cache() {
            let _ = c.execute("DELETE FROM meta WHERE key = 'update_check'", []);
        }
        if let Ok(b) = crate::notify::book(app_ref()) {
            let _ = b.notices().execute("DELETE FROM notifications WHERE key LIKE 'update:%'", []);
        }
    }
}

fn set_checked_at(secs_ago: f64) {
    let c = app_ref().cache().unwrap();
    let mut rec = update::update_status(&app()).unwrap();
    rec.checked_at = app::stamp_of((app::now_unix() - secs_ago) as i64);
    bagholder_market::stored::meta::set_meta(&c, "update_check", &serde_json::to_string(&rec).unwrap()).unwrap();
}

#[test]
fn test_update_check_flags_only_a_newer_release() {
    let _g = guard();
    assert!(update::parse_version(app::APP_VERSION).is_some(), "APP_VERSION must be MAJOR.MINOR.PATCH");
    assert_eq!(update::parse_version("v1.2.3"), Some((1, 2, 3)));
    assert_eq!(update::parse_version("1.10.0"), Some((1, 10, 0)));
    assert!(update::parse_version("v1.10.0") > update::parse_version("v1.9.9"));
    assert_eq!(update::parse_version("latest"), None);
    let mine = update::parse_version(app::APP_VERSION).unwrap();
    let newer = format!("v{}.{}.{}", mine.0, mine.1, mine.2 + 1);
    let older = "v0.9.0";
    let fakes = UpdateFakes::new(Some(update::GithubRelease { tag_name: format!("v{}", app::APP_VERSION), html_url: "https://github.com/x/y/releases/tag/v1".into(), ..Default::default() }));
    let rec = update::check_for_update(&app());
    assert_eq!((rec.ok, rec.update_available), (true, false), "same release: no flag");
    fakes.answer(Some(update::GithubRelease { tag_name: older.into(), html_url: "u".into(), ..Default::default() }));
    assert_eq!(update::check_for_update(&app()).update_available, false, "an older release never flags");
    fakes.answer(Some(update::GithubRelease {
        tag_name: newer.clone(),
        html_url: format!("https://github.com/ProfessorBagholder/Bagholder/releases/tag/{}", newer),
        ..Default::default()
    }));
    set_checked_at(update::UPDATE_EVERY.as_secs_f64() / 2.0);
    update::check_for_update_if_due(&app());
    assert_eq!(fakes.calls(), 0, "checked a minute ago: GitHub is not asked again");
    set_checked_at(update::UPDATE_EVERY.as_secs_f64() + 1.0);
    let rec = update::check_for_update_if_due(&app());
    assert_eq!((rec.update_available, rec.latest.as_str()), (true, newer.as_str()));
    let st = crate::status::status(&app());
    assert_eq!(
        (st.version, st.latest_version, st.update_available, st.update_url.clone()),
        (app::APP_VERSION.to_string(), newer.clone(), true, rec.url.clone())
    );
    fakes.answer(None);
    let rec = update::check_for_update(&app());
    assert_eq!((rec.ok, rec.update_available), (false, false), "offline: silent, no flag");
    fakes.answer(Some(update::GithubRelease { ..Default::default() }));
    assert_eq!(update::check_for_update(&app()).update_available, false, "no release published yet: nothing to flag");
}

#[test]
fn test_history_endpoint_validates_and_serves_bars() {
    let _g = guard();
    assert!(matches!(crate::feeds::history_payload(&app(), &crate::feeds::HistoryQuery::parse("symbol=RDDY")), crate::feeds::HistoryAnswer::Refused(_)));
    assert!(matches!(
        crate::feeds::history_payload(&app(), &crate::feeds::HistoryQuery::parse("symbol=RDDY&exchange=TSX&currency=CAD&kind=Shares&from=2026-08-25&to=2026-09-05&tf=2h")),
        crate::feeds::HistoryAnswer::Refused(_)
    ));
}

#[test]
fn test_a_daily_chart_is_answered_as_stored_while_a_due_read_runs_in_the_background() {
    let _g = guard();
    let app = app();
    let conn = app.cache().unwrap();
    let (today, now, _) = bagholder_market::clock_now();
    let from = bagholder_model::dates::shift_date(&today, -40);
    let day = bagholder_model::dates::shift_date(&today, -30);
    let px = bagholder_market::stored::bars::Ohlcv { open: Some(10.0), high: Some(10.5), low: Some(9.5), close: 10.2, volume: Some(1000.0) };
    let dlyq = bagholder_core::ListingKey::on("DLYQ", "TSX").unwrap();
    bagholder_market::stored::charts::upsert_price_history(&conn, &dlyq, &[bagholder_market::stored::bars::DayBar { date: day.clone(), px }], "test").unwrap();
    // read from the span's start, but long ago: the copy is stale and the span reaches today
    bagholder_market::stored::charts::mark_history_fetched(&conn, &dlyq, &from, "2020-01-02T00:00:00Z").unwrap();
    let q = crate::feeds::HistoryQuery::parse(&format!("symbol=DLYQ&exchange=TSX&currency=CAD&kind=Shares&from={from}&to={today}&tf=1d"));
    let inst = bagholder_market::history::chart_instrument(&q.read().0).keyed().unwrap();
    assert!(bagholder_market::history::daily_due(&conn, &inst, &from, &today, &today, now).unwrap(), "the stored copy is due a read");

    let crate::feeds::HistoryAnswer::Ok(h) = crate::feeds::history_payload(&app, &q) else { panic!("a known timeframe is answered") };
    let days: Vec<String> = match &h.bars {
        bagholder_market::stored::bars::ChartBars::Days(b) => b.iter().map(|b| b.date.clone()).collect(),
        _ => panic!("a daily chart answers days"),
    };
    assert_eq!(days, vec![day], "the stored bars are answered, not held back for the read");
    assert!(h.pending, "answered while the read is still under way, and the page is told to wait for it");

    // the read ends, whatever it found, and the page's document says so
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while crate::feeds::history_pending(&app, &q) {
        assert!(std::time::Instant::now() < deadline, "the background read ends");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // a read that found nothing (offline here) is not asked again at the next open
    assert!(!bagholder_market::history::daily_due(&conn, &inst, &from, &today, &today, now).unwrap());
    let crate::feeds::HistoryAnswer::Ok(again) = crate::feeds::history_payload(&app, &q) else { panic!() };
    assert!(!again.pending, "nothing is under way after a miss");
}

// ---------------------------------------------------------------------------
// VersionsTest
// ---------------------------------------------------------------------------

#[test]
fn test_a_row_moves_both_and_the_same_row_read_again_moves_neither() {
    let d = db();
    let (full_before, core_before) = crate::versions::versions(&d.conn).unwrap();
    news(&d.conn, "BBB", "A release");
    let (full_after, core_after) = crate::versions::versions(&d.conn).unwrap();
    assert_ne!(full_before, full_after);
    assert_ne!(core_before, core_after);
    assert_eq!(crate::versions::data_version(&d.conn).unwrap(), full_after);
    // read again, the same: only when it was read changed
    news(&d.conn, "BBB", "A release");
    assert_eq!(crate::versions::versions(&d.conn).unwrap(), (full_after, core_after));
}


// ---------------------------------------------------------------------------
// InAppUpdateTest
// ---------------------------------------------------------------------------

/// The Rust release names its archive `-rust-<target>`; any other asset on the release is not this copy's.
#[test]
fn test_release_assets_take_the_web_archive_by_name_and_ignore_the_rest() {
    let rel = |names: &[String]| update::GithubRelease {
        tag_name: "v2.0.0".into(),
        assets: names.iter().map(|n| update::GithubAsset { name: n.clone(), browser_download_url: format!("https://x/{}", n), size: n.len() as u64 }).collect(),
        ..Default::default()
    };
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let mine = format!("bagholder-v2.0.0-rust-{}.{}", update::target_triple(), ext);
    assert_eq!(update::archive_name("v2.0.0"), mine);
    // the pre-split name of a target archive is not this one's
    let bare = format!("bagholder-v2.0.0-{}.{}", update::target_triple(), ext);
    assert_eq!(update::release_assets(&rel(&[bare.clone(), format!("{}.sha256", bare)])), None);
    let got = update::release_assets(&rel(&["bagholder-v2.0.0-android.apk".into(), "bagholder-v2.0.0-web.zip".into(), mine.clone(), format!("{}.sha256", mine), "bagholder-v2.0.0-web.zip.sha256".into()]));
    let sha_name = format!("{}.sha256", mine);
    assert_eq!(got, Some(update::ReleaseAssets { archive: format!("https://x/{}", mine), sha: format!("https://x/{}", sha_name), archive_bytes: Some(mine.len() as u64), sha_bytes: Some(sha_name.len() as u64) }), "each with the size GitHub states");
    assert_eq!(update::release_assets(&rel(&["bagholder-v2.0.0-web.zip".into(), "bagholder-v2.0.0-web.zip.sha256".into()])), None, "another platform's archive is not this one's");
    assert_eq!(update::release_assets(&rel(&[mine.clone(), "bagholder-v2.0.0-android.apk".into()])), None, "nothing without its checksum");
}

/// GitHub is asked with the ETag of the answer kept: the same release asked again
/// is a 304 that changes nothing but when it was checked, and a changed one (its
/// archives attached, a newer tag) is read whole and offered.
#[test]
fn test_the_update_check_asks_with_its_etag_and_an_unchanged_release_is_kept() {
    let _g = guard();
    let mine = update::parse_version(app::APP_VERSION).unwrap();
    let newer = format!("v{}.{}.{}", mine.0, mine.1, mine.2 + 1);
    let release = update::GithubRelease { tag_name: newer.clone(), html_url: "https://github.com/x/y/releases/latest".into(), ..Default::default() };
    let _fakes = UpdateFakes::new(Some(release));
    let first = update::check_for_update(&app());
    assert!(first.ok && !first.etag.is_empty(), "{first:?}");
    let again = update::check_for_update(&app());
    assert_eq!((again.ok, again.latest.as_str(), again.etag.as_str(), again.update_available), (true, newer.as_str(), first.etag.as_str(), first.update_available), "a 304: the release kept");
    assert!(crate::app::parse_instant(&again.checked_at) >= crate::app::parse_instant(&first.checked_at));
    // what was offered is said again by this build: a release no newer than it is not offered
    let conn = app_ref().cache().unwrap();
    let mut kept: serde_json::Value = serde_json::to_value(&again).unwrap();
    kept["latest"] = json!(format!("v{}", app::APP_VERSION));
    kept["updateAvailable"] = json!(true);
    bagholder_market::stored::meta::set_meta(&conn, "update_check", &kept.to_string()).unwrap();
    assert!(!update::check_for_update(&app()).update_available, "the kept release is this build's own: not offered");
}

/// A copy that has just updated reads the record its earlier build kept, which
/// offered the version it now runs: before its first check it is offered nothing.
#[test]
fn test_a_record_kept_by_an_earlier_build_offers_nothing_this_build_runs() {
    let _g = guard();
    let _fakes = UpdateFakes::new(None);
    let conn = app_ref().cache().unwrap();
    let kept = json!({"ok": true, "updateAvailable": true, "latest": format!("v{}", app::APP_VERSION), "assets": {"archive": "a", "sha": "s"}});
    bagholder_market::stored::meta::set_meta(&conn, "update_check", &kept.to_string()).unwrap();
    assert!(!update::update_status(&app()).unwrap().update_available);
    let st = crate::status::status(&app());
    assert_eq!((st.update_available, st.can_update), (false, false), "no Update button for the running version");
    // a newer one kept is still offered
    let mine = update::parse_version(app::APP_VERSION).unwrap();
    let newer = json!({"ok": true, "updateAvailable": true, "latest": format!("v{}.{}.{}", mine.0, mine.1, mine.2 + 1), "assets": {"archive": "a", "sha": "s"}});
    bagholder_market::stored::meta::set_meta(&conn, "update_check", &newer.to_string()).unwrap();
    assert!(update::update_status(&app()).unwrap().update_available);
}

/// A copy that installs archives is offered a release only once this platform's
/// archive and its checksum are attached: GitHub publishes the release before its
/// archives are built, and an offer that cannot be pressed is not made.
#[test]
fn test_a_release_whose_archive_is_not_attached_yet_is_not_offered() {
    let _g = guard();
    let (home, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let release_copy = app::App::new(home.path().to_path_buf(), root.path().to_path_buf(), "127.0.0.1".into());
    assert_eq!(update::update_mode(&release_copy), "release", "no checkout: this copy installs archives");
    let mine = update::parse_version(app::APP_VERSION).unwrap();
    let newer = format!("v{}.{}.{}", mine.0, mine.1, mine.2 + 1);
    let archive = update::archive_name(&newer);
    let asset = |name: &str| update::GithubAsset { name: name.into(), browser_download_url: format!("https://github.com/x/{name}"), size: 10 };
    let release = |assets: Vec<update::GithubAsset>| update::GithubRelease { tag_name: newer.clone(), html_url: "https://github.com/x/y/releases/latest".into(), assets };
    // only another platform's archive so far: not offered, here or in the status
    let fakes = UpdateFakes::new(Some(release(vec![asset("bagholder-v9.9.9-rust-some-other-target.tar.gz")])));
    let rec = update::check_for_update(&release_copy);
    assert_eq!((rec.ok, rec.update_available, rec.latest.as_str()), (true, false, newer.as_str()));
    let st = crate::status::status(&release_copy);
    assert_eq!((st.update_available, st.can_update), (false, false));
    // the archive without its checksum: still not
    fakes.answer(Some(release(vec![asset(&archive)])));
    assert!(!update::check_for_update(&release_copy).update_available);
    // both attached: offered, and pressable
    fakes.answer(Some(release(vec![asset(&archive), asset(&format!("{archive}.sha256"))])));
    assert!(update::check_for_update(&release_copy).update_available);
    let st = crate::status::status(&release_copy);
    assert_eq!((st.update_available, st.can_update), (true, true));
}

/// The update-off half: the Host check takes a live request and is not reachable here.
#[test]
fn test_a_container_copy_binds_wide_keeps_the_host_check_and_never_updates() {
    let _g = guard();
    let mine = update::parse_version(app::APP_VERSION).unwrap();
    let newer = format!("v{}.{}.{}", mine.0, mine.1, mine.2 + 1);
    let _fakes = UpdateFakes::new(Some(update::GithubRelease {
        tag_name: newer.clone(),
        html_url: format!("https://github.com/x/y/releases/tag/{}", newer),
        assets: vec![update::GithubAsset { name: format!("bagholder-{}-web.zip", newer), browser_download_url: "u".into(), size: 1 }],
    }));
    std::env::set_var("BAGHOLDER_NO_UPDATE", "1");
    let rec = update::check_for_update(&app());
    let st = crate::status::status(&app());
    let out = update::start_update(&app());
    std::env::remove_var("BAGHOLDER_NO_UPDATE");
    assert_eq!((rec.ok, rec.update_available, rec.latest.as_str()), (true, true, newer.as_str()));
    assert_eq!((st.update_by.as_str(), st.update_url.clone()), ("image", update::image_page()), "told of the release, sent to the image");
    assert_eq!((out.ok, out.error.as_deref()), (false, Some(update::UPDATES_OFF_MESSAGE)));
    assert_eq!(crate::status::status(&app()).update_by, "app");
}

#[test]
fn test_update_button_refuses_during_a_sync() {
    let _g = guard();
    let _fakes = UpdateFakes::new(None);
    let conn = app_ref().cache().unwrap();
    bagholder_market::stored::meta::set_meta(&conn, "update_check", &json!({"updateAvailable": true, "latest": "v9.9.9", "assets": {"archive": "z", "sha": "s"}}).to_string()).unwrap();
    {
        let mut st = app_ref().state.lock().unwrap();
        st.syncing = true;
        st.updating.clear();
    }
    let during = update::start_update(&app());
    app().state.lock().unwrap().syncing = false;
    assert_eq!(during.ok, false);
    bagholder_market::stored::meta::set_meta(&conn, "update_check", &json!({"updateAvailable": false}).to_string()).unwrap();
    assert_eq!(update::start_update(&app()).ok, false, "nothing to install");
}

// ---------------------------------------------------------------------------
// news: a searched ticker
// ---------------------------------------------------------------------------

use bagholder_market::news::{self, Ask, Clock, Net, NetError, Readers, WireAnswer};
use bagholder_market::stored::feeds::{Feed, NewsItem};

#[test]
fn test_a_listing_is_read_under_its_own_venues_form_and_never_placed_by_its_ticker() {
    // The chip names the listing by its venue: a CSE listing is read under TMX's CSE form, a US
    // one from Nasdaq, whose items name the symbols they belong to. Nothing places a ticker.
    let _g = guard();
    let seen = std::sync::Mutex::new((Vec::<String>::new(), None::<String>));
    let get = |url: &str, _: &[(&str, &str)]| -> Result<String, NetError> {
        seen.lock().unwrap().0.push(url.to_string());
        Ok(r#"{"data": {"rows": []}}"#.into())
    };
    let post = |_: &str, body: &Value, _: &[(&str, &str)]| -> Result<Value, NetError> {
        seen.lock().unwrap().1 = Some(body["variables"]["symbol"].as_str().unwrap_or("").to_string());
        Ok(json!({"data": {"news": [{"newsid": "3", "headline": "QIMC Engages", "source": "TMX Newsfile", "datetime": "2026-09-14T09:13:00-04:00"}]}}))
    };
    let net = Net { get: &get, post: &post, article: &news::no_article, pace: false };
    let wire = |s: &str, e: &str, cl: &Clock| news::fetch_symbol(&net, s, e, cl);
    let extra = |_: Feed, _: &Ask| -> Result<Option<Vec<NewsItem>>, NetError> { Ok(Some(vec![])) };
    let readers = Readers { wire: &wire, extra: &extra };
    let none = |_: &str| Ok(vec![]);
    let qimc = bagholder_core::ListingKey::on("QIMC", "CSE").unwrap();
    let out = serde_json::to_value(crate::feeds::news_symbol_payload_with(&app(), &qimc, "CSE", "CAD", &readers, &none)).unwrap();
    assert_eq!((out["source"].as_str().unwrap(), seen.lock().unwrap().1.clone()), ("tmx", Some("QIMC:CNX".to_string())));
    *seen.lock().unwrap() = (vec![], None);
    let ko = bagholder_core::ListingKey::on("KO", "NYSE").unwrap();
    let out = serde_json::to_value(crate::feeds::news_symbol_payload_with(&app(), &ko, "NYSE", "USD", &readers, &none)).unwrap();
    assert_eq!((out["source"].as_str().unwrap(), out["exchange"].as_str().unwrap(), seen.lock().unwrap().1.is_some()), ("nasdaq", "NYSE", false));
}

#[test]
fn test_a_searched_ticker_is_read_from_every_source_under_the_name_tmx_gives() {
    let _g = guard();
    let c = app_ref().cache().unwrap();
    let now = bagholder_market::clock_now().1 as i64;
    // every source read a moment ago: only a forced read asks them again
    for k in news::EXTRA_SOURCES {
        bagholder_market::stored::meta::set_meta(&c, &format!("news_source_fetched:{}:SXHI@XTSE", k.as_str()), &Clock::at(now).stamp()).unwrap();
    }
    let read = std::sync::Mutex::new((None::<(String, String)>, Vec::<String>::new()));
    let wire = |s: &str, e: &str, _: &Clock| {
        read.lock().unwrap().0 = Some((s.to_string(), e.to_string()));
        (Feed::Tmx, Some(WireAnswer::default()))
    };
    let extra = |_: Feed, ask: &Ask| -> Result<Option<Vec<NewsItem>>, NetError> {
        read.lock().unwrap().1.push(ask.name.clone());
        Ok(Some(vec![]))
    };
    // TMX's answers for the symbol: the TSX listing's name is this listing's; another venue's is never taken
    let listing = |_: &str| {
        Ok(vec![
            bagholder_model::wire::SymbolMatch { symbol: "SXHI".into(), name: "Some CSE Listing".into(), exchange: "CSE".into(), currency: "CAD".into(), ..Default::default() },
            bagholder_model::wire::SymbolMatch { symbol: "SXHI".into(), name: "Ninepoint SpaceX HighShares ETF".into(), exchange: "TSX".into(), currency: "CAD".into(), ..Default::default() },
        ])
    };
    let sxhi = bagholder_core::ListingKey::on("SXHI", "TSX").unwrap();
    let out = serde_json::to_value(crate::feeds::news_symbol_payload_with(&app(), &sxhi, "TSX", "", &Readers { wire: &wire, extra: &extra }, &listing)).unwrap();
    assert_eq!(out["exchange"], "TSX");
    let got = read.lock().unwrap().clone();
    assert_eq!(got.0, Some(("SXHI".to_string(), "TSX".to_string())));
    assert!(!got.1.is_empty() && got.1.iter().all(|n| n == "Ninepoint SpaceX HighShares ETF"), "every source asked, forced, under the name TMX gives");
}

/// A checkout builds its update in the Cargo workspace under rust/, and pulls at the repository root.
#[test]
fn test_a_checkout_builds_in_the_rust_workspace_and_pulls_at_the_repository_root() {
    let _g = guard();
    assert!(app().root.join("rust/Cargo.toml").is_file(), "the root is the repository's");
    assert_eq!(update::cargo_dir(&app()), app().root.join("rust"));
    assert!(update::cargo_dir(&app()).join("Cargo.toml").is_file());
}

/// Every place the code waits on a clock, by file, with why it may. A wait that is
/// not here fails the build: a new one is either replaced by waiting for the thing
/// itself (`events::park_until`, a deadline that is known) or argued for in
/// here, with the reason it stays: this list is the one place timers are argued for.
const TIMED_WAITS: [(&str, usize, &str); 25] = [
    ("market/src/localmodel.rs", 2, "a child process coming up: it has no readiness signal"),
    ("market/src/pdftext.rs", 1, "a child process with a deadline: std has no wait with one"),
    ("net/src/client.rs", 1, "a test's stand-in peer that answers a byte at a time, slower than the fetch is given, to show the fetch ends at its deadline"),
    ("net/src/machine.rs", 1, "every host's request rate on the one limiter (Yahoo, SEDAR+, the SEC, fund companies, news feeds, the archive at TMX): a turn taken, waited for with no lock held"),
    ("server/src/agents/fetch.rs", 2, "a client's metadata document: looking its name up gets what is left of the fetch's five seconds, since the system's resolver keeps no deadline of its own; one in its tests, a resolver too slow for it"),
    ("server/src/agents/listener.rs", 1, "agents switched off: the listener takes no connection from then on, and what is already in hand gets at most five seconds to finish, so a connection held open cannot keep it serving"),
    ("server/src/agents/tunnel.rs", 2, "a way's setup command (Cloudflare's sign-in and tunnel, ngrok's authtoken, unpacking a program Bagholder installs) with a deadline: std has no wait with one; and a tunnel that ended on its own started again after its wait (`again_wait`, SPEC remote-7), on the ended tunnel's own thread, once per end"),
    ("server/src/app.rs", 4, "`wait` itself, measured on the wall clock (`Wall`) so a deadline a sleeping machine passed is met on waking, looking at that clock once a minute as cron does; three in its test"),
    ("server/src/broker_reads.rs", 1, "Wealthsimple's reads: until the next pull window (weekdays 2 PM Mountain), the next balances read while a page is open, or a failed read's rest ending"),
    ("server/src/docs.rs", 2, "a ticket's quote, every five seconds while a page shows that ticket and not a moment longer: Wealthsimple offers no quote push; a listing's Options card, its chain read every fifteen minutes while a page shows it (brief 83), looked at every five seconds so a card no longer shown is let go and one shown again is read again: Cboe offers no push"),
    ("server/src/due.rs", 1, "the figure path's reads: until the next known deadline (the day turning in the person's zone, the Bank's 16:30, a close settling, a payer's window, a source's rest ending, a minute for quotes while the app runs, and with no page open a quiet market's next open or `QUIET_RECHECK`, each a deadline its own source or calendar states)"),
    ("server/src/events.rs", 7, "`park_until_or` itself, the 40 ms gather; four in its tests (the day turning is the scheduler's, `due.rs`; signals that never stop, bounded so the old gathering fails rather than hangs)"),
    ("server/src/feeds.rs", 11, "outside sources that offer no push, each only while wanted; known deadlines; the market universes kept fresh every half hour while the app runs (the owner, 2026-11-02)"),
    ("server/src/filings.rs", 3, "the regulators offer no push: the daily sweep of the filers held, the gap between two reads at one regulator, and a person's pace at the source"),
    ("server/src/http/mod.rs", 1, "the five seconds requests in hand are given to finish when the app stops"),
    ("server/src/http/remote.rs", 1, "the page's address asked from outside while it comes up, every few seconds for at most ten minutes, until it asks for the sign-in: Cloudflare offers no push for a name beginning to answer"),
    ("server/src/http/stream.rs", 1, "the event stream's keep-alive comment, every fifteen seconds while it is idle, so a connection that died is noticed: the transport's, not a poll"),
    ("server/src/login.rs", 8, "the sign-in browser: frames and a DevTools socket, only during a sign-in"),
    ("server/src/notify.rs", 4, "its stream's heartbeat (folded into /api/events in stage 6, with the page's structure); three in its tests"),
    ("server/src/options_card.rs", 1, "its test's look for the card's loop to have read and to have let go, every 20 ms for at most twenty seconds: the loop says neither to anyone but the page's stream"),
    ("server/src/orders/brackets.rs", 1, "the bracket engine, parked until a bracket is live: a stop's five-second cadence (SPEC §6)"),
    ("server/src/orders/readback.rs", 1, "Wealthsimple offers no order push: read only while an order is live or shown"),
    ("server/src/orders/ticket.rs", 2, "a ticket's sale waits on Wealthsimple confirming a bracket's exit cancelled, and on the sale's own answer, a second at a time for at most thirty: Wealthsimple pushes neither"),
    ("server/src/session.rs", 1, "the token's refresh deadline"),
    ("server/src/update.rs", 3, "child processes with a deadline: std has no wait with one"),
];

#[test]
fn test_no_wait_on_a_clock_that_is_not_accounted_for() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    // every form a wait on a clock takes: the app's own `wait` with any duration, a
    // thread's or a task's sleep, a bounded park or condvar wait, a timeout, an
    // interval (a stream's keep-alive included), a receive with a deadline
    let forms = regex::Regex::new(r"\.wait\([^)]|thread::sleep|park_until_or\(|wait_timeout|time::sleep|time::timeout|\binterval\(|recv_timeout|sleep_until").unwrap();
    let timed = |line: &str| {
        let l = line.trim_start();
        !l.starts_with("//") && forms.is_match(l)
    };
    // the scan finds each form
    for violation in ["if app.wait(QUOTE_EVERY) {", "std::thread::sleep(d);", "bus.park_until_or(&app, d, f)", "c.wait_timeout(g, d)", "tokio::time::sleep(d).await", "tokio::time::timeout(d, f).await", "KeepAlive::new().interval(KEEPALIVE)", "rx.recv_timeout(d)", "tokio::time::sleep_until(t)"] {
        assert!(timed(violation), "the scan misses {violation}");
    }
    assert!(!timed("child.wait()"), "a process's end is not a clock");
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut dirs = vec![crates.clone()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "tests" && name != "target" {
                    dirs.push(p);
                }
            } else if name.ends_with(".rs") && !name.starts_with("tests") {
                let n = std::fs::read_to_string(&p).unwrap().lines().filter(|l| timed(l)).count();
                if n > 0 {
                    found.push((p.strip_prefix(&crates).unwrap().to_string_lossy().replace('\\', "/"), n));
                }
            }
        }
    }
    found.sort();
    let want: Vec<(String, usize)> = TIMED_WAITS.iter().map(|(f, n, _)| (f.to_string(), *n)).collect();
    assert_eq!(found, want, "a wait on a clock was added or removed: argue for it in TIMED_WAITS, the list of timers that remain");
}

/// A stand-in for the server: a shell script in `dir`, run by `sh`, that the
/// update replaces. The version kept under `previous` records that it ran.
#[cfg(unix)]
fn update_stand_in(home: &std::path::Path, dir: &std::path::Path) -> std::path::PathBuf {
    let ran = home.join("previous-ran");
    std::fs::create_dir_all(home.join("previous")).unwrap();
    std::fs::write(home.join("previous").join("bagholder"), format!("echo previous > '{}'\nexit 0\n", ran.display())).unwrap();
    // the new version dies at once, inside the healthy window
    std::fs::write(dir.join("bagholder"), "exit 7\n").unwrap();
    ran
}

#[cfg(unix)]
fn assert_failure_said(home: &std::path::Path, tag: &str) {
    assert!(!home.join("update-pending").exists(), "the marker is spent");
    assert!(!home.join("previous").exists(), "the kept copies are back in place, not left behind");
    let a = app::App::new(home.to_path_buf(), home.to_path_buf(), "127.0.0.1".into());
    update::recall_failure(&a);
    let said = a.state.lock().unwrap().update_error.clone();
    assert!(said.starts_with("Update failed") && said.contains(tag), "the restarted server says the update failed: {said:?}");
    let again = app::App::new(home.to_path_buf(), home.to_path_buf(), "127.0.0.1".into());
    update::recall_failure(&again);
    assert_eq!(again.state.lock().unwrap().update_error, "", "said once, by the server the supervisor started");
}

#[cfg(unix)]
fn supervise_stand_in(home: &std::path::Path, dir: &std::path::Path) -> i32 {
    let exe = dir.join("bagholder");
    update::supervise_child(home, dir, update::UPDATE_HEALTHY_SEC, || {
        let mut c = std::process::Command::new("sh");
        c.arg(&exe);
        c
    })
}

#[test]
#[cfg(unix)]
fn test_a_new_version_that_dies_in_the_window_is_rolled_back_and_the_header_says_so() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ran = update_stand_in(home.path(), dir.path());
    update::write_pending(home.path(), &update::Pending { tag: "v99.0.0".into(), git: None, at: None }).unwrap();
    assert_eq!(supervise_stand_in(home.path(), dir.path()), 0, "the previous version is started again and runs");
    assert_eq!(std::fs::read_to_string(&ran).unwrap().trim(), "previous");
    assert!(std::fs::read_to_string(dir.path().join("bagholder")).unwrap().contains("previous-ran"), "the previous executable is in place");
    assert_failure_said(home.path(), "v99.0.0");
}

#[test]
#[cfg(unix)]
fn test_a_new_version_that_migrated_and_died_gets_the_stores_back_as_the_update_found_them() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ran = update_stand_in(home.path(), dir.path());
    let at = jiff::Timestamp::now() - jiff::SignedDuration::from_secs(2);
    // the new version's migration: the book as it found it in snapshots/, the migrated one in place
    let snaps = home.path().join("snapshots");
    std::fs::create_dir_all(&snaps).unwrap();
    let stamp = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
    std::fs::write(snaps.join(format!("book-v24-{stamp}.db")), "the book as the update found it").unwrap();
    std::fs::write(home.path().join("book.db"), "the book the new version migrated").unwrap();
    std::fs::write(home.path().join("book.db-wal"), "the migrated version's log").unwrap();
    std::fs::write(home.path().join("market.db"), "not migrated: no snapshot of it").unwrap();
    update::write_pending(home.path(), &update::Pending { tag: "v99.0.0".into(), git: None, at: Some(at.to_string()) }).unwrap();
    assert_eq!(supervise_stand_in(home.path(), dir.path()), 0);
    assert_eq!(std::fs::read_to_string(&ran).unwrap().trim(), "previous");
    assert_eq!(std::fs::read_to_string(home.path().join("book.db")).unwrap(), "the book as the update found it");
    assert!(!home.path().join("book.db-wal").exists(), "the migrated version's log goes with it");
    assert_eq!(std::fs::read_to_string(home.path().join("market.db")).unwrap(), "not migrated: no snapshot of it");
    assert_failure_said(home.path(), "v99.0.0");
}

#[test]
#[cfg(unix)]
fn test_a_new_version_whose_stores_cannot_be_put_back_is_left_in_place_and_said() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let _ran = update_stand_in(home.path(), dir.path());
    // the snapshots folder is not a folder: what the update migrated cannot be known
    std::fs::write(home.path().join("snapshots"), "not a folder").unwrap();
    update::write_pending(home.path(), &update::Pending { tag: "v99.0.0".into(), git: None, at: Some(jiff::Timestamp::now().to_string()) }).unwrap();
    supervise_stand_in(home.path(), dir.path());
    assert!(!std::fs::read_to_string(dir.path().join("bagholder")).unwrap().contains("previous-ran"), "the previous executable is not put over stores it cannot read");
    let said = std::fs::read_to_string(home.path().join("update-failed")).unwrap();
    assert!(said.contains("the new version is left in place"), "{said}");
}

#[test]
#[cfg(unix)]
fn test_a_git_checkout_goes_back_to_its_commit_when_the_new_version_dies() {
    let home = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("target");
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .current_dir(root.path())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    std::fs::write(root.path().join(".gitignore"), "target/\n").unwrap();
    std::fs::write(root.path().join("page.html"), "before\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "before"]);
    let before = git(&["rev-parse", "HEAD"]);
    std::fs::write(root.path().join("page.html"), "after\n").unwrap();
    git(&["commit", "-q", "-am", "after"]);
    let ran = update_stand_in(home.path(), &dir);
    let back = update::GitRestore { root: root.path().to_path_buf(), commit: before.clone() };
    update::write_pending(home.path(), &update::Pending { tag: "v99.0.0".into(), git: Some(back), at: None }).unwrap();
    assert_eq!(supervise_stand_in(home.path(), &dir), 0, "the previous version is started again, not left stopped");
    assert_eq!(std::fs::read_to_string(&ran).unwrap().trim(), "previous");
    assert_eq!(git(&["rev-parse", "HEAD"]), before, "the checkout is back on the commit before the pull");
    assert_eq!(std::fs::read_to_string(root.path().join("page.html")).unwrap(), "before\n");
    assert_failure_said(home.path(), "v99.0.0");
}

// ---------------------------------------------------------------------------
// LocalModelTest
// ---------------------------------------------------------------------------

#[test]
fn test_a_test_app_never_turns_the_local_model_on() {
    let _g = guard();
    // what the filings path asks of the model: whether one is up, and a wait for one coming
    assert!(!bagholder_market::enrich::summary_available());
    assert!(!bagholder_market::enrich::wait_for_summary(0.0));
    // the model has no folder at all, so none outside this app's home; and nothing was started
    let home = crate::tests_common::app().home.clone();
    let folder = bagholder_market::localmodel::folder();
    assert!(folder.as_ref().map_or(true, |f| f.starts_with(&home)), "the model folder {:?} is outside {:?}", folder, home);
    assert_eq!(folder, None, "only the running server turns the model on");
    assert_eq!(bagholder_market::localmodel::status(), "off", "nothing detected, downloaded or started");
}

/// A checkout's update builds the page of the pulled commit before the server
/// that carries it; a page that does not build, or no npm to build it, fails the
/// update before the server is built (and `pull` puts the previous commit back).
#[cfg(unix)]
#[test]
fn test_a_checkout_builds_its_page_then_its_server_and_stops_at_the_first_failure() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let (root, bin, log) = (t.path().join("checkout"), t.path().join("bin"), t.path().join("calls"));
    std::fs::create_dir_all(root.join("web")).unwrap();
    std::fs::create_dir_all(root.join("rust")).unwrap();
    std::fs::write(root.join("web/package.json"), "{}").unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    // each records its name, its folder and its arguments; one named in `fail` fails, saying so
    let stand_in = |name: &str| {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\necho \"{name} $(basename \"$(pwd -P)\") $*\" >> '{}'\nif grep -qx \"{name} $*\" '{}' 2>/dev/null; then echo \"{name} broke\" >&2; exit 1; fi\n", log.display(), t.path().join("fail").display())).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    stand_in("npm");
    stand_in("cargo");
    let find = |cmd: &str| Some(bin.join(cmd)).filter(|p| p.is_file());
    let calls = || -> Vec<String> {
        let c = std::fs::read_to_string(&log).map(|t| t.lines().map(String::from).collect()).unwrap_or_else(|_| vec![]);
        std::fs::remove_file(&log).ok();
        c
    };
    let fail = |what: &str| std::fs::write(t.path().join("fail"), what).unwrap();

    update::build_checkout(&root, &root.join("rust"), &find).unwrap();
    assert_eq!(calls(), ["npm web ci", "npm web run build", "cargo rust build --release --bins"], "the page, then the server that carries it");

    fail("npm ci");
    assert_eq!(update::build_checkout(&root, &root.join("rust"), &find), Err("the page did not build: npm ci failed: npm broke".to_string()));
    assert_eq!(calls(), ["npm web ci"], "nothing built after a step that failed");

    fail("npm run build");
    assert_eq!(update::build_checkout(&root, &root.join("rust"), &find), Err("the page did not build: npm run build failed: npm broke".to_string()));
    assert_eq!(calls(), ["npm web ci", "npm web run build"]);

    fail("cargo build --release --bins");
    assert_eq!(update::build_checkout(&root, &root.join("rust"), &find), Err("the new version did not build: cargo broke".to_string()));
    assert_eq!(calls().len(), 3);

    // no npm: the update fails saying so, and no server is built with a page of another commit
    std::fs::remove_file(bin.join("npm")).unwrap();
    let why = update::build_checkout(&root, &root.join("rust"), &find).unwrap_err();
    assert!(why.contains("npm is not on the PATH"), "{why}");
    assert!(calls().is_empty());
}

/// Each place the running app writes to the terminal, and why the person needs it
/// there; every other line the app says goes to its log (`app::log`). Command-line
/// tools (`src/bin`, and the server's own subcommands) print their output, which is
/// what they are for.
const TERMINAL: [(&str, usize, &str); 10] = [
    ("server/src/agents/tunnel.rs", 7, "the `tunnel-guard` subcommand, a child the server starts: why it could not start or keep the tunnel reaches the Agents panel through its standard error, which the server reads"),
    ("server/src/app.rs", 1, "`say`: where to open the app, and whether orders are live"),
    ("server/src/logfile.rs", 3, "the log itself cannot be written or was started twice: the terminal is all that is left"),
    ("server/src/main.rs", 6, "the browser could not be opened (open the address yourself), no port could be bound, `--version`; `mcp` with no data folder to read; a command started for work that has already ended (`BAGHOLDER_EXIT_WITH`), before any log is open; a first word that is no command this build runs"),
    ("server/src/mcp.rs", 2, "the `mcp` subcommand's failure to start or to serve: its standard output is the protocol, so its client reads what went wrong from standard error"),
    ("server/src/read_sources.rs", 8, "the `read-sources` and `health` subcommands' own output"),
    ("server/src/outside_debts_check.rs", 3, "a command the person runs once: its usage, its counts, and why it failed"),
    ("server/src/pull_broker.rs", 4, "the `pull` subcommand's own output"),
    ("server/src/demo.rs", 3, "the `demo` subcommand's own output"),
    ("server/src/capacity.rs", 3, "the `capacity` subcommand's own output: the table row by row as it is measured, then the verdict"),
];

/// The terminal the app was started from says only what the person needs there
/// (owner, 2026-10-07: "WHY do you keep printing this crap?"): every other line goes
/// to the log on disk, through `app::log` and `bagholder_core::log`. The request
/// tracer (`BAGHOLDER_LOG_REQUESTS`, a developer's switch, off by default) and the
/// core log's own fallback before a sink is set are the only other writers.
#[test]
fn test_the_terminal_says_only_what_the_person_needs() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let print = regex::Regex::new(r"\b(e?println!|e?print!)\(").unwrap();
    let allowed_elsewhere = ["net/src/client.rs", "core/src/log.rs"];
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut dirs = vec![crates.clone()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(&crates).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                if !rel.ends_with("/bin") && !rel.ends_with("/tests") && !rel.contains("target") {
                    dirs.push(p);
                }
                continue;
            }
            if !rel.ends_with(".rs") || !rel.contains("/src/") || rel.contains("/src/tests") || rel.ends_with("build.rs") || allowed_elsewhere.contains(&rel.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let n = text.lines().filter(|l| !l.trim_start().starts_with("//") && print.is_match(l)).count();
            if n > 0 {
                found.push((rel, n));
            }
        }
    }
    found.sort();
    let mut want: Vec<(String, usize)> = TERMINAL.iter().map(|(f, n, _)| (f.to_string(), *n)).collect();
    want.sort();
    assert_eq!(found, want, "a line written to the terminal was added or removed: route it through `app::log`, or argue for it in TERMINAL");
}

/// `SPEC.md` keeps one rule a line, each opened by its permanent id, an invisible
/// anchor (`<a id="…"></a>`, after a list marker or a table's first pipe), so a
/// rule can be named and linked. Every line that states a rule carries one, no id
/// is on two lines, and every id ever given is in `docs/spec-ids.md`: listed while
/// its rule stands, marked retired once it goes, so no id is ever given to a
/// second rule.
#[test]
fn test_every_rule_of_the_spec_has_an_id_given_once() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = std::fs::read_to_string(root.join("SPEC.md")).unwrap();
    let registry = std::fs::read_to_string(root.join("docs/spec-ids.md")).unwrap();
    let anchor = regex::Regex::new(r#"^\s*(?:(?:[-*+]|\d+\.)\s+|\|\s*)?<a id="([a-z0-9-]+)"></a>"#).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for (n, line) in spec.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || regex::Regex::new(r"^\|[\s:|-]+\|$").unwrap().is_match(t) {
            continue;
        }
        let id = anchor.captures(line).unwrap_or_else(|| panic!("SPEC.md line {} states a rule with no id: {line:.80}", n + 1))[1].to_string();
        assert!(ids.insert(id.clone()), "SPEC.md line {}: the id {id} is on another line too", n + 1);
    }
    let row = regex::Regex::new(r"^- `([a-z0-9-]+)`( retired)?$").unwrap();
    let (mut standing, mut retired) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for line in registry.lines().filter_map(|l| row.captures(l)) {
        let id = line[1].to_string();
        assert!(!standing.contains(&id) && !retired.contains(&id), "docs/spec-ids.md lists {id} twice");
        if line.get(2).is_some() { retired.insert(id) } else { standing.insert(id) };
    }
    let given_again: Vec<_> = ids.intersection(&retired).collect();
    assert!(given_again.is_empty(), "ids retired and given again: {given_again:?}");
    let unlisted: Vec<_> = ids.difference(&standing).collect();
    assert!(unlisted.is_empty(), "ids in SPEC.md that docs/spec-ids.md does not list: {unlisted:?}");
    let gone: Vec<_> = standing.difference(&ids).collect();
    assert!(gone.is_empty(), "ids docs/spec-ids.md lists as standing that SPEC.md no longer has (mark them retired): {gone:?}");
}

/// A pull request runs the Rust suite when the only change is a markdown file a
/// test reads: every `.md` file a Rust test opens is named in `bin/ci-gates.sh`,
/// so a change to it alone still runs the test that holds it. Any other markdown
/// does not.
#[test]
fn test_every_markdown_file_a_test_reads_runs_the_tests_when_it_changes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let gate = std::fs::read_to_string(root.join("bin/ci-gates.sh")).unwrap();
    let named = regex::Regex::new(r#"join\("([A-Za-z0-9_./-]+\.md)"\)"#).unwrap();
    let mut read = std::collections::BTreeSet::new();
    let mut stack = vec![root.join("rust/crates")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().map(Result::unwrap) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                for c in named.captures_iter(&std::fs::read_to_string(&path).unwrap()) {
                    read.insert(c[1].to_string());
                }
            }
        }
    }
    assert!(read.contains("SPEC.md"), "the scan found no markdown read: {read:?}");
    for file in &read {
        assert!(gate.contains(file), "ci-gates.sh does not run the Rust suite on a pull request that changes only {file}, which a test reads");
    }
}

/// The capacity budget in `capacity.rs` is the one `docs/architecture.md` §16 states.
#[test]
fn test_the_capacity_budget_is_the_one_the_architecture_states() {
    use crate::capacity::*;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let arch = std::fs::read_to_string(root.join("docs/architecture.md")).unwrap();
    for stated in [
        format!("| Startup to the first figure | {} s |", STARTUP_MS / 1000),
        format!("| An added trade, its request answered | {ANSWER_MS} ms |"),
        format!("| An added trade, to its figures on the stream | {} s |", TO_FIGURES_MS / 1000),
        format!("| A small import, to its figures on the stream | {} s |", TO_FIGURES_MS / 1000),
        format!("`PI_SLOWDOWN` = {PI_SLOWDOWN}"),
        "`BALANCES_EVERY` ÷ accounts at four times the reference size".to_string(),
        "`QUOTES_EVERY` ÷ priced holdings at that size".to_string(),
    ] {
        assert!(arch.contains(&stated), "docs/architecture.md §16 does not state: {stated}");
    }
    assert_eq!(GROWTH_LIMIT, 2.0, "§16: the work at four times the reference size is under twice the work at it");
    assert!(arch.contains("is under twice the work at the reference size"));
    for (op, _, _, issue) in OVER_BUDGET {
        assert!(Op::ALL.iter().any(|o| o.name() == *op), "OVER_BUDGET names no operation: {op}");
        assert!(regex::Regex::new(r"^#\d+$").unwrap().is_match(issue), "{op}'s entry names its issue as #N: {issue}");
    }
}

/// Every way the repository starts a copy of the app on a data folder that is not
/// the person's own names `BAGHOLDER_EXIT_WITH`, so the copy ends with the work
/// that started it (brief 64, 6): the scratch command in `CLAUDE.md`, the browser
/// tests' server, any workflow, and the capacity job's probes. A start is a line
/// naming `BAGHOLDER_HOME` (or a capacity probe's command); the process to end with
/// must be named within the same start.
#[test]
fn every_copy_the_repository_starts_on_another_folder_ends_with_its_starter() {
    fn missing(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        let mut out = Vec::new();
        for (n, l) in lines.iter().enumerate() {
            if l.contains("BAGHOLDER_HOME") || l.contains("\"capacity\", \"probe\"") || l.contains("\"tunnel-guard\".into()") {
                let window = lines[n.saturating_sub(12)..(n + 13).min(lines.len())].join("\n");
                if !window.contains("BAGHOLDER_EXIT_WITH") && !window.contains("exit_with::VAR") {
                    out.push(format!("{}: {}", n + 1, l.trim()));
                }
            }
        }
        out
    }
    // the scan finds a start that names no process to end with, and passes one that does
    assert_eq!(missing("BAGHOLDER_HOME=/tmp/x target/release/bagholder").len(), 1);
    assert!(missing("BAGHOLDER_EXIT_WITH=$PPID BAGHOLDER_HOME=/tmp/x target/release/bagholder").is_empty());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    // and an agents' tunnel, through its guard (docs/plans/agents-from-anywhere.md, §4.4)
    let mut files = vec![root.join("CLAUDE.md"), root.join("rust/crates/server/src/capacity.rs"), root.join("rust/crates/server/src/agents/tunnel.rs")];
    for dir in ["web/e2e", ".github/workflows"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if matches!(p.extension().and_then(|x| x.to_str()), Some("mjs" | "yml" | "yaml")) {
                files.push(p);
            }
        }
    }
    let mut starts = 0;
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        starts += text.lines().filter(|l| l.contains("BAGHOLDER_HOME") || l.contains("\"capacity\", \"probe\"") || l.contains("\"tunnel-guard\".into()")).count();
        let m = missing(&text);
        assert!(m.is_empty(), "{} starts a copy that names no BAGHOLDER_EXIT_WITH: {m:?}", f.display());
    }
    assert!(starts >= 4, "the scratch command, the browser tests' server, the capacity probes and the tunnel's guard: {starts}");
}


/// Every background loop the server has (`pub fn …_loop`, in any module) is started
/// by `serve()`, in a `spawn_with` of its own: a loop written and never started
/// would leave its work undone with every test passing.
#[test]
fn test_every_loop_is_started_by_serve() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let main = std::fs::read_to_string(src.join("main.rs")).unwrap();
    let from = main.find("fn serve() -> i32 {").expect("serve() in main.rs");
    let serve = &main[from..];
    let serve = &serve[..serve.find("\n}\n").expect("serve()'s end")];
    let spawned: Vec<&str> = serve.lines().filter(|l| l.contains("spawn_with(")).collect();
    let loop_fn = regex::Regex::new(r"(?m)^pub fn ([a-z_]+_loop)\(").unwrap();
    let mut dirs = vec![src.clone()];
    let mut loops = Vec::new();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                loops.extend(loop_fn.captures_iter(&text).map(|c| c[1].to_string()));
            }
        }
    }
    assert!(loops.len() >= 10, "the loops were found: {loops:?}");
    let not_started: Vec<&String> = loops.iter().filter(|name| !spawned.iter().any(|l| l.contains(&format!("::{name}")) || l.contains(&format!(" {name}")) || l.contains(&format!("({name}")))).collect();
    assert!(not_started.is_empty(), "loops serve() never starts: {not_started:?}");
}
