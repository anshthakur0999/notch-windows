//! Google Calendar: the sign-in (your normal browser, a one-time listener on 127.0.0.1, PKCE), the
//! saved sign-in, and the next two days of events.
//!
//! Everything slow runs on short-lived worker threads. They write what they learn into one shared
//! state and post `WM_APP_CALENDAR`; the UI thread then reads a `snapshot()`. Nothing here draws.
//!
//! Stored in `%APPDATA%\Notch`: `gcal.token` (the refresh token, encrypted by Windows for this user
//! only) and `calendar.json` (the last events, so the list is there offline). Disconnect deletes both.

use crate::http::{self, Fail};
use crate::oauth;
use crate::store::{now_secs, write_atomic};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, SYSTEMTIME, WPARAM};
use windows::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
/// Only what the list needs; the answers stay small.
const FIELDS: &str = "items(status,summary,location,description,hangoutLink,eventType,start,end,attendees(self,responseStatus),conferenceData/entryPoints(entryPointType,uri))";
/// How long Notch waits for the browser's answer.
pub const WAIT_SECS: i64 = 300;
/// The list covers today and tomorrow.
const DAYS: i64 = 2;

// ---------------------------------------------------------------- what the UI gets

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Service {
    Meet,
    Zoom,
    Teams,
    Other,
}

impl Service {
    pub fn label(self) -> &'static str {
        match self {
            Service::Meet => "Google Meet",
            Service::Zoom => "Zoom",
            Service::Teams => "Teams",
            Service::Other => "Video call",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Join {
    pub service: Service,
    pub url: String,
}

/// One event. Times are Unix seconds; an all-day event's are the UTC midnights of its first day and
/// the day after its last (calendar days, not instants).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub title: String,
    pub start: i64,
    pub end: i64,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub join: Option<Join>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub email: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Auth {
    /// Not connected.
    #[default]
    Out,
    /// The browser is open and Notch is waiting for its answer.
    Waiting,
    Denied,
    TimedOut,
    /// Could not reach Google while signing in.
    NoNet,
    /// Anything else Google said while signing in (the details are safe to copy: no tokens).
    Failed(String),
    Connected,
    /// Google no longer accepts the saved sign-in (removed in the Google account, say).
    Expired,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub auth: Auth,
    pub events: Vec<Event>,
    /// When the events were last read, as Unix seconds.
    pub fetched: Option<i64>,
    /// A read is under way.
    pub loading: bool,
    /// The last read failed for want of a connection.
    pub offline: bool,
    /// The last read failed for another reason (Google's own word for it).
    pub problem: Option<String>,
    pub account: Account,
    /// While `Waiting`: when Notch stops waiting.
    pub wait_until: i64,
}

// ---------------------------------------------------------------- shared state

#[derive(Default)]
struct Shared {
    snap: Snapshot,
    dir: PathBuf,
    hwnd: isize,
    msg: u32,
    /// Bumped by anything that makes running workers' results stale (a new sign-in, Cancel, Disconnect).
    rev: u32,
    /// The access token and when it expires; the refresh token that gets new ones.
    access: Option<(String, i64)>,
    refresh: Option<String>,
    /// Where "Open browser again" goes, and what Cancel / "Not now" go back to.
    auth_url: String,
    before: Auth,
}

static ST: OnceLock<Mutex<Shared>> = OnceLock::new();

fn lock() -> MutexGuard<'static, Shared> {
    ST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Changes the shared state, then tells the UI thread.
fn update(f: impl FnOnce(&mut Shared)) {
    let (h, m) = {
        let mut s = lock();
        f(&mut s);
        (s.hwnd, s.msg)
    };
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut core::ffi::c_void)), m, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn snapshot() -> Snapshot {
    lock().snap.clone()
}

#[derive(Serialize, Deserialize)]
struct Saved {
    refresh: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    #[serde(default)]
    fetched: i64,
    #[serde(default)]
    events: Vec<Event>,
}

fn token_path(dir: &Path) -> PathBuf {
    dir.join("gcal.token")
}

fn cache_path(dir: &Path) -> PathBuf {
    dir.join("calendar.json")
}

/// Reads the saved sign-in and the cached events (if any). Called once, before any worker runs.
pub fn start(hwnd: HWND, msg: u32, dir: &Path) {
    let saved = std::fs::read(token_path(dir)).ok().and_then(|b| oauth::unprotect(&b)).and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
    let cache = std::fs::read_to_string(cache_path(dir)).ok().and_then(|t| serde_json::from_str::<Cache>(&t).ok());
    if saved.is_none() {
        let _ = std::fs::remove_file(cache_path(dir)); // events of a sign-in that is gone (a Disconnect that raced a read)
    }
    let mut s = lock();
    s.hwnd = hwnd.0 as isize;
    s.msg = msg;
    s.dir = dir.to_path_buf();
    if let Some(t) = saved {
        s.refresh = Some(t.refresh);
        s.snap.account = Account { name: t.name, email: t.email };
        s.snap.auth = Auth::Connected;
        if let Some(c) = cache {
            s.snap.events = c.events;
            s.snap.fetched = Some(c.fetched).filter(|&f| f > 0);
        }
    }
}

fn save_cache(dir: &Path, fetched: i64, events: &[Event]) {
    if let Ok(json) = serde_json::to_vec(&Cache { fetched, events: events.to_vec() }) {
        let _ = write_atomic(&cache_path(dir), &json);
    }
}

// ---------------------------------------------------------------- the calls the UI makes

/// Starts a sign-in: opens the browser and waits for its answer on a worker thread.
pub fn connect() {
    let started = {
        let mut s = lock();
        if s.snap.auth == Auth::Waiting {
            false
        } else {
            s.before = if s.snap.auth == Auth::Expired { Auth::Expired } else { Auth::Out };
            s.rev += 1;
            true
        }
    };
    if !started {
        return;
    }
    let rev = lock().rev;
    update(|s| {
        s.snap.auth = Auth::Waiting;
        s.snap.wait_until = now_secs() as i64 + WAIT_SECS;
    });
    let _ = std::thread::Builder::new().name("notch-gcal-auth".into()).spawn(move || sign_in(rev));
}

/// Cancel, or "Not now" on a failure screen: back to what it was before the sign-in began.
pub fn dismiss() {
    update(|s| {
        s.rev += 1;
        s.snap.auth = std::mem::take(&mut s.before);
    });
}

pub fn reopen_browser() {
    let url = lock().auth_url.clone();
    open_url(&url);
}

/// Reads the events again (does nothing unless connected, or while a read is already running).
pub fn refresh() {
    refresh_after(0);
}

/// The same, but only if the last read is at least `min_age` seconds old.
pub fn refresh_after(min_age: i64) {
    let rev = {
        let mut s = lock();
        let fresh = s.snap.fetched.is_some_and(|f| now_secs() as i64 - f < min_age);
        if s.snap.auth != Auth::Connected || s.snap.loading || fresh {
            return;
        }
        s.snap.loading = true;
        s.rev
    };
    update(|_| {});
    let _ = std::thread::Builder::new().name("notch-gcal-fetch".into()).spawn(move || fetch_job(rev));
}

/// A read is under way.
pub fn loading() -> bool {
    lock().snap.loading
}

/// Signs out of Google (if it can be reached), then deletes the saved sign-in and the events.
pub fn disconnect() {
    let (refresh, dir) = {
        let s = lock();
        (s.refresh.clone(), s.dir.clone())
    };
    update(|s| {
        s.rev += 1;
        s.access = None;
        s.refresh = None;
        s.before = Auth::Out;
        s.snap = Snapshot { account: Account::default(), ..Default::default() };
    });
    let _ = std::fs::remove_file(token_path(&dir));
    let _ = std::fs::remove_file(cache_path(&dir));
    if let Some(r) = refresh {
        // best effort: offline, the token simply stays valid at Google until it is removed there
        let _ = std::thread::Builder::new().name("notch-gcal-revoke".into()).spawn(move || {
            let _ = http::request("POST", REVOKE_URL, &[("Content-Type", "application/x-www-form-urlencoded")], format!("token={}", oauth::pct(&r)).as_bytes());
        });
    }
}

/// Opens a web address in the default browser. Only `https://` ones are ever opened: the addresses
/// come from calendar data, which other people can write.
pub fn open_url(url: &str) {
    if url.starts_with("https://") {
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

// ---------------------------------------------------------------- sign-in

fn finish(rev: u32, auth: Auth) {
    update(|s| {
        if s.rev == rev {
            s.snap.auth = auth;
        }
    });
}

fn current(rev: u32) -> bool {
    lock().rev == rev
}

/// Reads the request line of what the browser sent, and answers it.
fn read_redirect(stream: &mut std::net::TcpStream, state: &str) -> oauth::Redirect {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 4096];
    let mut n = 0;
    while n < buf.len() && !buf[..n].contains(&b'\n') {
        match stream.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    let text = String::from_utf8_lossy(&buf[..n]);
    oauth::parse_request(text.lines().next().unwrap_or(""), state)
}

fn sign_in(rev: u32) {
    let (Some(rand), Some(state_rand)) = (oauth::random(32), oauth::random(16)) else {
        return finish(rev, Auth::Failed("Windows could not make a random number".into()));
    };
    let (verifier, state) = (oauth::b64url(&rand), oauth::b64url(&state_rand));
    let Some(challenge) = oauth::challenge(&verifier) else { return finish(rev, Auth::Failed("Windows could not hash the sign-in code".into())) };
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else { return finish(rev, Auth::Failed("Could not open a local port to hear Google's answer".into())) };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return finish(rev, Auth::Failed("Could not read the local port".into())) };
    let _ = listener.set_nonblocking(true);
    let url = oauth::auth_url(port, &challenge, &state);
    update(|s| {
        if s.rev == rev {
            s.auth_url = url.clone();
        }
    });
    open_url(&url);

    let deadline = Instant::now() + Duration::from_secs(WAIT_SECS as u64);
    let (code, mut stream) = loop {
        if !current(rev) {
            return; // cancelled
        }
        if Instant::now() >= deadline {
            return finish(rev, Auth::TimedOut);
        }
        match listener.accept() {
            Ok((mut stream, _)) => match read_redirect(&mut stream, &state) {
                oauth::Redirect::Code(c) => break (c, stream),
                oauth::Redirect::Error(e) => {
                    let denied = e == "access_denied";
                    let _ = stream.write_all(oauth::page(if denied { oauth::Outcome::Denied } else { oauth::Outcome::Failed }).as_bytes());
                    return finish(rev, if denied { Auth::Denied } else { Auth::Failed(format!("Google said: {e}")) });
                }
                oauth::Redirect::Other => {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            },
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    drop(listener); // one answer, then the port closes

    let redirect = format!("http://127.0.0.1:{port}");
    let tokens = token_call(&[("code", &code), ("code_verifier", &verifier), ("grant_type", "authorization_code"), ("redirect_uri", &redirect)]);
    let t = match tokens {
        Ok(t) => t,
        Err(e) => {
            let _ = stream.write_all(oauth::page(oauth::Outcome::Failed).as_bytes());
            return finish(rev, e.auth());
        }
    };
    let (Some(refresh), true) = (t.refresh.clone(), current(rev)) else {
        let _ = stream.write_all(oauth::page(oauth::Outcome::Failed).as_bytes());
        return finish(rev, Auth::Failed("Google did not send a refresh token".into()));
    };
    let (name, email) = t.id_token.as_deref().map(oauth::id_claims).unwrap_or_default();
    let dir = lock().dir.clone();
    let stored = serde_json::to_vec(&Saved { refresh: refresh.clone(), name: name.clone(), email: email.clone() })
        .ok()
        .and_then(|j| oauth::protect(&j))
        .is_some_and(|b| write_atomic(&token_path(&dir), &b).is_ok());
    if !stored {
        let _ = stream.write_all(oauth::page(oauth::Outcome::Failed).as_bytes());
        return finish(rev, Auth::Failed("Could not save the sign-in securely on this PC".into()));
    }
    let _ = stream.write_all(oauth::page(oauth::Outcome::Connected).as_bytes());
    drop(stream);
    update(|s| {
        if s.rev == rev {
            s.refresh = Some(refresh);
            s.access = Some((t.access, now_secs() as i64 + t.expires_in));
            s.snap = Snapshot { auth: Auth::Connected, account: Account { name, email }, loading: true, ..Default::default() };
            s.before = Auth::Out;
        }
    });
    fetch_job(rev);
}

// ---------------------------------------------------------------- Google's token endpoint

struct Tokens {
    access: String,
    expires_in: i64,
    refresh: Option<String>,
    id_token: Option<String>,
}

enum Err {
    Offline,
    /// Google's `error` value (`invalid_grant`, ...) and its description.
    Rejected(String, String),
    Other(String),
}

impl From<Fail> for Err {
    fn from(f: Fail) -> Err {
        match f {
            Fail::Offline => Err::Offline,
            Fail::Other(m) => Err::Other(m),
        }
    }
}

impl Err {
    /// What a failed sign-in shows.
    fn auth(self) -> Auth {
        match self {
            Err::Offline => Auth::NoNet,
            Err::Rejected(e, d) if d.is_empty() => Auth::Failed(format!("Google said: {e}")),
            Err::Rejected(e, d) => Auth::Failed(format!("Google said: {e} ({d})")),
            Err::Other(m) => Auth::Failed(m),
        }
    }
}

fn token_call(pairs: &[(&str, &str)]) -> Result<Tokens, Err> {
    let mut body: Vec<(&str, &str)> = vec![("client_id", oauth::CLIENT_ID)];
    if let Some(secret) = oauth::CLIENT_SECRET {
        body.push(("client_secret", secret));
    }
    body.extend_from_slice(pairs);
    let body = body.iter().map(|(k, v)| format!("{k}={}", oauth::pct(v))).collect::<Vec<_>>().join("&");
    let r = http::request("POST", TOKEN_URL, &[("Content-Type", "application/x-www-form-urlencoded")], body.as_bytes())?;
    let j: serde_json::Value = serde_json::from_slice(&r.body).map_err(|_| Err::Other(format!("Google sent back something unreadable (status {})", r.status)))?;
    let text = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
    if let Some(e) = text("error") {
        return Err(Err::Rejected(e, text("error_description").unwrap_or_default()));
    }
    match text("access_token") {
        Some(access) if r.status == 200 => Ok(Tokens { access, expires_in: j.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3000), refresh: text("refresh_token"), id_token: text("id_token") }),
        _ => Err(Err::Other(format!("Google's answer had no access token (status {})", r.status))),
    }
}

/// A valid access token: the one in hand, or a new one from the refresh token.
fn access_token() -> Result<String, Err> {
    let refresh = {
        let s = lock();
        if let Some((t, exp)) = &s.access {
            if *exp > now_secs() as i64 + 60 {
                return Ok(t.clone());
            }
        }
        s.refresh.clone().ok_or_else(|| Err::Rejected("invalid_grant".into(), String::new()))?
    };
    let t = token_call(&[("refresh_token", &refresh), ("grant_type", "refresh_token")])?;
    lock().access = Some((t.access.clone(), now_secs() as i64 + t.expires_in));
    Ok(t.access)
}

// ---------------------------------------------------------------- reading events

fn fetch_job(rev: u32) {
    let result = fetch();
    let dir = lock().dir.clone();
    let now = now_secs() as i64;
    if let Ok(events) = &result {
        if current(rev) {
            save_cache(&dir, now, events);
        }
    }
    update(|s| {
        if s.rev != rev {
            return;
        }
        s.snap.loading = false;
        match result {
            Ok(events) => {
                s.snap.events = events;
                s.snap.fetched = Some(now);
                s.snap.offline = false;
                s.snap.problem = None;
            }
            Err(Err::Offline) => s.snap.offline = true,
            Err(Err::Rejected(e, _)) if e == "invalid_grant" => s.snap.auth = Auth::Expired,
            Err(Err::Rejected(e, d)) => s.snap.problem = Some(if d.is_empty() { e } else { format!("{e}: {d}") }),
            Err(Err::Other(m)) => s.snap.problem = Some(m),
        }
    });
}

fn fetch() -> Result<Vec<Event>, Err> {
    let now = now_secs() as i64;
    let today = local_day(now);
    let (min, max) = (local_midnight(today), local_midnight(today + DAYS));
    let url = format!(
        "{EVENTS_URL}?timeMin={}&timeMax={}&singleEvents=true&orderBy=startTime&maxResults=100&fields={}",
        oauth::pct(&fmt_utc(min)),
        oauth::pct(&fmt_utc(max)),
        oauth::pct(FIELDS)
    );
    for attempt in 0..2 {
        let token = access_token()?;
        let r = http::request("GET", &url, &[("Authorization", &format!("Bearer {token}"))], b"")?;
        match r.status {
            200 => return parse_events(&String::from_utf8_lossy(&r.body)).map_err(Err::Other),
            // the access token was refused: forget it and try once with a fresh one
            401 if attempt == 0 => lock().access = None,
            401 => return Err(Err::Rejected("invalid_grant".into(), String::new())),
            s => return Err(Err::Rejected(api_reason(&r.body).unwrap_or_else(|| format!("status {s}")), String::new())),
        }
    }
    Err(Err::Other("could not read the calendar".into()))
}

/// Google's own word for what went wrong (`accessNotConfigured`, `rateLimitExceeded`, ...).
fn api_reason(body: &[u8]) -> Option<String> {
    let j: serde_json::Value = serde_json::from_slice(body).ok()?;
    let e = j.get("error")?;
    e.pointer("/errors/0/reason").or_else(|| e.get("status")).and_then(|v| v.as_str()).map(str::to_string)
}

#[derive(Deserialize, Default)]
struct Item {
    #[serde(default)]
    status: String,
    summary: Option<String>,
    location: Option<String>,
    description: Option<String>,
    #[serde(rename = "hangoutLink")]
    hangout: Option<String>,
    #[serde(rename = "eventType")]
    kind: Option<String>,
    start: Option<When>,
    end: Option<When>,
    attendees: Option<Vec<Attendee>>,
    #[serde(rename = "conferenceData")]
    conf: Option<Conf>,
}

#[derive(Deserialize, Default)]
struct When {
    date: Option<String>,
    #[serde(rename = "dateTime")]
    date_time: Option<String>,
}

#[derive(Deserialize)]
struct Attendee {
    #[serde(rename = "self")]
    me: Option<bool>,
    #[serde(rename = "responseStatus")]
    response: Option<String>,
}

#[derive(Deserialize)]
struct Conf {
    #[serde(rename = "entryPoints")]
    entries: Option<Vec<Entry>>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "entryPointType")]
    kind: Option<String>,
    uri: Option<String>,
}

/// The list for the events API's answer: cancelled, declined and working-location entries are left out.
pub fn parse_events(json: &str) -> Result<Vec<Event>, String> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        items: Vec<Item>,
    }
    let a: Answer = serde_json::from_str(json).map_err(|e| format!("unreadable events: {e}"))?;
    Ok(a.items.into_iter().filter_map(event_of).collect())
}

fn event_of(i: Item) -> Option<Event> {
    let declined = i.attendees.as_deref().unwrap_or_default().iter().any(|a| a.me == Some(true) && a.response.as_deref() == Some("declined"));
    if i.status == "cancelled" || declined || i.kind.as_deref() == Some("workingLocation") {
        return None;
    }
    let (s, e) = (i.start.as_ref()?, i.end.as_ref()?);
    let (start, end, all_day) = match (&s.date_time, &e.date_time) {
        (Some(a), Some(b)) => (parse_rfc3339(a)?, parse_rfc3339(b)?, false),
        _ => (parse_date(s.date.as_deref()?)?, parse_date(e.date.as_deref()?)?, true),
    };
    let join = find_join(i.hangout.as_deref(), i.conf.as_ref(), i.location.as_deref(), i.description.as_deref());
    // the place is the first line of the location, and never a bare web address
    let place = i.location.as_deref().and_then(|l| l.lines().next()).map(str::trim).filter(|l| !l.starts_with("http")).unwrap_or("");
    let title = i.summary.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("(No title)");
    Some(Event { title: title.chars().take(120).collect(), start, end, all_day, place: place.chars().take(80).collect(), join })
}

// ---------------------------------------------------------------- the Join button

fn service_of(host: &str) -> Service {
    let under = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    if host == "meet.google.com" {
        Service::Meet
    } else if under("zoom.us") || under("zoom.com") {
        Service::Zoom
    } else if host == "teams.microsoft.com" || host == "teams.live.com" {
        Service::Teams
    } else {
        Service::Other
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#', ':']).next()?;
    (!host.is_empty() && !host.contains('@')).then(|| host.to_ascii_lowercase())
}

/// Every `https://` address in `text`, trailing punctuation removed.
fn urls(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("https://").map(move |(at, _)| {
        let rest = &text[at..];
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>)]}".contains(c)).unwrap_or(rest.len());
        rest[..end].trim_end_matches(['.', ',', ';', ':'])
    })
}

/// The call link of an event. Google's own fields are trusted for any https address; a link found in
/// free text (the location or description, which an invitation's sender writes) only counts when its
/// host really is Meet, Zoom or Teams: `zoom.us.example.com` does not.
fn find_join(hangout: Option<&str>, conf: Option<&Conf>, location: Option<&str>, description: Option<&str>) -> Option<Join> {
    let trusted = hangout.into_iter().chain(conf.and_then(|c| c.entries.as_deref()).unwrap_or_default().iter().filter(|e| e.kind.as_deref() == Some("video")).filter_map(|e| e.uri.as_deref()));
    for u in trusted {
        if let Some(h) = host_of(u) {
            return Some(Join { service: service_of(&h), url: u.to_string() });
        }
    }
    [location, description].into_iter().flatten().flat_map(urls).find_map(|u| {
        let service = service_of(&host_of(u)?);
        (service != Service::Other).then(|| Join { service, url: u.to_string() })
    })
}

// ---------------------------------------------------------------- time

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 } as i64) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `2026-11-26T10:00:00+05:30`, `...Z` and `...:00.000Z` as Unix seconds.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let day = parse_date(date)? / 86400;
    let clock = rest.get(..8)?;
    let (h, m, sec) = (clock.get(0..2)?.parse::<i64>().ok()?, clock.get(3..5)?.parse::<i64>().ok()?, clock.get(6..8)?.parse::<i64>().ok()?);
    let tail = rest[8..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match tail {
        "Z" | "z" => 0,
        t if t.len() == 6 && (t.starts_with('+') || t.starts_with('-')) => {
            let secs = t.get(1..3)?.parse::<i64>().ok()? * 3600 + t.get(4..6)?.parse::<i64>().ok()? * 60;
            if t.starts_with('-') { -secs } else { secs }
        }
        _ => return None,
    };
    Some(day * 86400 + h * 3600 + m * 60 + sec - offset)
}

/// `2026-11-26` as the UTC midnight that begins it.
fn parse_date(s: &str) -> Option<i64> {
    let (y, m, d) = (s.get(0..4)?.parse::<i64>().ok()?, s.get(5..7)?.parse::<u32>().ok()?, s.get(8..10)?.parse::<u32>().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&d) && s.len() == 10).then(|| days_from_civil(y, m, d) * 86400)
}

/// `2026-11-26T00:00:00Z`.
pub fn fmt_utc(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

fn systime(y: i64, m: u32, d: u32, secs: i64) -> SYSTEMTIME {
    SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wHour: (secs / 3600) as u16, wMinute: (secs % 3600 / 60) as u16, wSecond: (secs % 60) as u16, ..Default::default() }
}

/// The local calendar day (as days since 1970-01-01) of an instant, and the seconds since local midnight.
pub fn local_parts(t: i64) -> (i64, u32) {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let utc = systime(y, m, d, t.rem_euclid(86400));
    let mut local = SYSTEMTIME::default();
    // shortcut: if Windows cannot convert, the UTC day and time are used; the list is then off by the time zone
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return (t.div_euclid(86400), t.rem_euclid(86400) as u32);
    }
    (days_from_civil(local.wYear as i64, local.wMonth as u32, local.wDay as u32), local.wHour as u32 * 3600 + local.wMinute as u32 * 60 + local.wSecond as u32)
}

pub fn local_day(t: i64) -> i64 {
    local_parts(t).0
}

/// The instant a local calendar day begins.
pub fn local_midnight(day: i64) -> i64 {
    let (y, m, d) = civil_from_days(day);
    let local = systime(y, m, d, 0);
    let mut utc = SYSTEMTIME::default();
    if unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc) }.is_err() {
        return day * 86400;
    }
    days_from_civil(utc.wYear as i64, utc.wMonth as u32, utc.wDay as u32) * 86400 + utc.wHour as i64 * 3600 + utc.wMinute as i64 * 60 + utc.wSecond as i64
}

/// "Thu 26 Nov" for a calendar day.
pub fn day_label(day: i64) -> String {
    const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (_, m, d) = civil_from_days(day);
    format!("{} {d} {}", WD[(day + 4).rem_euclid(7) as usize], MON[m as usize - 1])
}

pub fn hhmm(secs_of_day: u32) -> String {
    format!("{:02}:{:02}", secs_of_day / 3600, secs_of_day % 3600 / 60)
}

/// "45 min", "1 h", "1 h 30 min".
pub fn duration(mins: i64) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "just now", "2 min ago", "3 h ago", "2 d ago".
pub fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86400),
    }
}

/// The events that still matter at `now`, each with the day it is listed under (0 today, 1
/// tomorrow), all-day ones first within a day, otherwise in start order. An event that began
/// yesterday and is still running is today's.
pub fn by_day(events: &[Event], now: i64) -> Vec<(usize, usize)> {
    let today = local_day(now);
    let mut out: Vec<(usize, usize)> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let (first, over) = if e.all_day { (e.start.div_euclid(86400), e.end.div_euclid(86400) <= today) } else { (local_day(e.start), e.end <= now) };
            let day = first.max(today) - today;
            (!over && day < DAYS).then_some((day as usize, i))
        })
        .collect();
    out.sort_by_key(|&(day, i)| (day, !events[i].all_day));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(title: &str, start: i64, end: i64, all_day: bool) -> Event {
        Event { title: title.into(), start, end, all_day, place: String::new(), join: None }
    }

    #[test]
    fn calendar_dates_convert_both_ways_and_match_known_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(days_from_civil(2026, 11, 26), 20783);
        for z in [-800_000, -1, 0, 59, 60, 365, 11016, 20783, 40_000, 2_900_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z, "{y}-{m}-{d}");
        }
        assert_eq!(civil_from_days(20783), (2026, 11, 26));
        assert_eq!(civil_from_days(11016), (2000, 2, 29), "a leap day");
    }

    #[test]
    fn timestamps_parse_with_offsets_zulu_and_fractions() {
        let utc = days_from_civil(2026, 11, 26) * 86400 + 4 * 3600 + 30 * 60;
        assert_eq!(parse_rfc3339("2026-11-26T10:00:00+05:30"), Some(utc));
        assert_eq!(parse_rfc3339("2026-11-26T04:30:00Z"), Some(utc));
        assert_eq!(parse_rfc3339("2026-11-26T04:30:00.000Z"), Some(utc));
        assert_eq!(parse_rfc3339("2026-11-25T23:30:00-05:00"), Some(utc));
        for bad in ["2026-11-26", "2026-11-26T10:00:00", "2026-13-26T10:00:00Z", "2026-11-26T10:00:00+0530", "nonsense", ""] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn times_format_for_the_events_query() {
        assert_eq!(fmt_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(fmt_utc(parse_rfc3339("2026-11-26T04:30:09Z").unwrap()), "2026-11-26T04:30:09Z");
    }

    #[test]
    fn a_local_day_starts_at_its_midnight_and_the_next_one_follows() {
        let now = now_secs() as i64;
        let day = local_day(now);
        let start = local_midnight(day);
        assert!(start <= now && now < local_midnight(day + 1), "now is inside today");
        assert_eq!(local_day(start), day, "midnight belongs to its own day");
        assert_eq!(local_day(start - 1), day - 1, "and the second before it to the day before");
        assert_eq!(local_parts(start).1, 0);
        assert!((82800..=90000).contains(&(local_midnight(day + 1) - start)), "a day is 23 to 25 hours");
    }

    #[test]
    fn labels_and_durations_read_naturally() {
        assert_eq!(day_label(days_from_civil(2026, 11, 26)), "Thu 26 Nov");
        assert_eq!(day_label(days_from_civil(2026, 11, 27)), "Fri 27 Nov");
        assert_eq!(day_label(0), "Thu 1 Jan");
        assert_eq!(hhmm(9 * 3600 + 5 * 60), "09:05");
        assert_eq!((duration(45), duration(60), duration(90), duration(0)), ("45 min".into(), "1 h".into(), "1 h 30 min".into(), "0 min".into()));
        assert_eq!((ago(5), ago(59), ago(120), ago(7200), ago(200_000), ago(-5)), ("just now".into(), "just now".into(), "2 min ago".into(), "2 h ago".into(), "2 d ago".into(), "just now".into()));
    }

    const ANSWER: &str = r#"{"items":[
      {"status":"confirmed","summary":"Standup","start":{"dateTime":"2026-11-26T11:00:00+05:30"},"end":{"dateTime":"2026-11-26T11:30:00+05:30"},"hangoutLink":"https://meet.google.com/abc-defg-hij","location":"Room 4B"},
      {"status":"confirmed","summary":"Sprint 42","start":{"date":"2026-11-26"},"end":{"date":"2026-11-28"}},
      {"status":"cancelled","summary":"Gone","start":{"dateTime":"2026-11-26T12:00:00Z"},"end":{"dateTime":"2026-11-26T13:00:00Z"}},
      {"summary":"Declined one","attendees":[{"self":true,"responseStatus":"declined"}],"start":{"dateTime":"2026-11-26T12:00:00Z"},"end":{"dateTime":"2026-11-26T13:00:00Z"}},
      {"summary":"Someone else declined","attendees":[{"responseStatus":"declined"},{"self":true,"responseStatus":"accepted"}],"start":{"dateTime":"2026-11-26T12:00:00Z"},"end":{"dateTime":"2026-11-26T13:00:00Z"}},
      {"summary":"Home","eventType":"workingLocation","start":{"date":"2026-11-26"},"end":{"date":"2026-11-27"}},
      {"summary":"  ","start":{"dateTime":"2026-11-26T14:00:00Z"},"end":{"dateTime":"2026-11-26T15:00:00Z"},"location":"https://zoom.us/j/123?pwd=abc."},
      {"summary":"No end","start":{"dateTime":"2026-11-26T14:00:00Z"}}
    ]}"#;

    #[test]
    fn the_events_answer_becomes_a_list_without_cancelled_declined_or_working_location_entries() {
        let list = parse_events(ANSWER).unwrap();
        let titles: Vec<_> = list.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Standup", "Sprint 42", "Someone else declined", "(No title)"], "an entry without an end is skipped too");
        let standup = &list[0];
        assert_eq!((standup.start, standup.end), (parse_rfc3339("2026-11-26T05:30:00Z").unwrap(), parse_rfc3339("2026-11-26T06:00:00Z").unwrap()));
        assert_eq!(standup.place, "Room 4B");
        assert_eq!(standup.join, Some(Join { service: Service::Meet, url: "https://meet.google.com/abc-defg-hij".into() }));
        let sprint = &list[1];
        assert!(sprint.all_day);
        assert_eq!((sprint.end - sprint.start) / 86400, 2, "a two-day all-day event");
        assert_eq!(list[3].place, "", "a web address is not shown as a place");
        assert_eq!(list[3].join.as_ref().unwrap().url, "https://zoom.us/j/123?pwd=abc", "trailing punctuation is not part of the link");
        assert_eq!(parse_events("{}").unwrap(), []);
        assert!(parse_events("not json").is_err());
    }

    #[test]
    fn only_real_meeting_hosts_are_trusted_in_free_text() {
        let join = |loc: &str, desc: &str| find_join(None, None, Some(loc), Some(desc)).map(|j| j.service);
        assert_eq!(join("", "Join: https://us02web.zoom.us/j/1"), Some(Service::Zoom));
        assert_eq!(join("https://teams.microsoft.com/l/meetup-join/x", ""), Some(Service::Teams));
        assert_eq!(join("", "<a href=\"https://meet.google.com/xyz\">link</a>"), Some(Service::Meet));
        assert_eq!(join("https://zoom.us.evil.example/j/1", ""), None, "a look-alike host");
        assert_eq!(join("https://evilzoom.us/j/1", ""), None, "a suffix that is not a subdomain");
        assert_eq!(join("http://zoom.us/j/1", ""), None, "plain http");
        assert_eq!(join("https://user@zoom.us/j/1", ""), None, "credentials in the address");
        assert_eq!(join("https://example.com/agenda", ""), None, "any other site");
        assert_eq!(join("", ""), None);
        // Google's own fields are trusted for any https address, never for anything else
        let conf = Conf { entries: Some(vec![Entry { kind: Some("phone".into()), uri: Some("tel:+1555".into()) }, Entry { kind: Some("video".into()), uri: Some("https://webex.example.com/j/9".into()) }]) };
        assert_eq!(find_join(None, Some(&conf), None, None).map(|j| j.service), Some(Service::Other));
        assert_eq!(find_join(Some("javascript:alert(1)"), None, None, None), None);
        assert_eq!(Service::Other.label(), "Video call");
    }

    #[test]
    fn the_list_keeps_today_and_tomorrow_puts_all_day_first_and_drops_what_is_over() {
        // noon today, so that an hour or two either way is still today whenever the test runs
        let today = local_day(now_secs() as i64);
        let now = local_midnight(today) + 12 * 3600;
        let at = |day: i64, h: i64| local_midnight(day) + h * 3600;
        let all_day = |first: i64, last: i64| ev("all", first * 86400, (last + 1) * 86400, true);
        let events = vec![
            ev("over", now - 7200, now - 3600, false),
            ev("running", now - 1800, now + 1800, false),
            ev("later", now + 3600, now + 7200, false),
            all_day(today, today),
            ev("tomorrow", at(today + 1, 9), at(today + 1, 10), false),
            ev("after", at(today + 2, 9), at(today + 2, 10), false),
            all_day(today - 3, today - 1),
            all_day(today - 1, today + 1),
            ev("overnight", now - 3600, now + 3600, false),
        ];
        let got: Vec<_> = by_day(&events, now).into_iter().map(|(d, i)| (d, events[i].title.as_str())).collect();
        assert_eq!(
            got,
            [(0, "all"), (0, "all"), (0, "running"), (0, "later"), (0, "overnight"), (1, "tomorrow")],
            "an all-day run that ended yesterday and an event two days out are left out"
        );
    }

    #[test]
    fn an_event_that_began_yesterday_and_still_runs_is_listed_today() {
        let now = now_secs() as i64;
        let e = ev("overnight", local_midnight(local_day(now)) - 600, now + 60, false);
        assert_eq!(by_day(&[e], now), [(0, 0)]);
    }

    #[test]
    fn google_error_bodies_give_a_short_reason() {
        assert_eq!(api_reason(br#"{"error":{"code":403,"errors":[{"reason":"accessNotConfigured"}],"status":"PERMISSION_DENIED"}}"#).as_deref(), Some("accessNotConfigured"));
        assert_eq!(api_reason(br#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#).as_deref(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(api_reason(b"<html>"), None);
    }

    #[test]
    fn only_https_addresses_are_opened() {
        // nothing to observe without launching a browser: this only has to not panic on odd input
        for u in ["", "file:///c:/windows/system32/calc.exe", "ms-settings:", "http://example.com", "javascript:1"] {
            open_url(u);
        }
    }
}
