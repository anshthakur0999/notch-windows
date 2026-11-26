//! The Calendar tab: connect, the wait for the browser, the failure screens, the list of the next
//! events (with its banners and empty and loading states), and the account screen. What it shows
//! comes from `gcal::Snapshot`; `Page::build` turns that into the rows both the drawing and the
//! hit-testing use, so a button is always where it is drawn.

use super::*;
use crate::gcal::{self, Auth, Snapshot};
use crate::render::{F, Renderer, color, mix};

/// Side margin of the tab's content, and its width.
const PAD: f32 = 17.0;
const W: f32 = EXPANDED_W - 2.0 * PAD;
/// Centre line of the "Today" row, and where the list (or the first banner) begins.
const HEAD_CY: f32 = 77.0;
const LIST_Y: f32 = 98.0;
const BANNER_H: f32 = 48.0;
/// The capsule on the collapsed pill while Notch waits for the browser, and the short "connected" one.
pub const CAL_W: f32 = 216.0;
pub const CAL_TOAST_W: f32 = 200.0;
/// The heads-up peek: the event, when it starts, and its Join button.
pub const CAL_PEEK_W: f32 = 270.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalBtn {
    Connect,
    Cancel,
    Reopen,
    Retry,
    NotNow,
    Copy,
    Refresh,
    Account,
    Back,
    Open,
    Disconnect,
    Confirm,
    Keep,
    More,
    /// The heads-up row of the account page, and one choice of the heads-up control (minutes; 0 = off).
    Heads,
    Set(u8),
    /// Join, on the pill's heads-up peek.
    PeekJoin,
}

/// Which of the tab's two pages is asked for once connected.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Screen {
    #[default]
    Main,
    Account,
    Confirm,
    /// The heads-up choice, a step down from the account page.
    Heads,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Connect,
    Waiting,
    Denied,
    TimedOut,
    NoNet,
    Failed,
    Skeleton,
    Empty,
    List,
    Account,
    Heads,
}

/// What the collapsed pill's calendar capsule is saying.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Waiting,
    Toast,
    /// A heads-up peek: whether it has a Join button, and whether it is the "starting now" one.
    Peek { join: bool, now: bool },
}

/// The heads-up peek's words.
pub struct PeekData {
    pub title: String,
    pub sub: String,
}

/// "in 10 min" or "starting now", then the place when there is no Join button to take its room.
pub fn peek_sub(now: bool, mins: i64, place: &str, join: bool) -> String {
    let mut s = if now || mins <= 0 { "starting now".to_string() } else { format!("in {mins} min") };
    if !join && !place.is_empty() {
        s += &format!(" \u{00B7} {place}");
    }
    s
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    AllDay { title: String },
    Event { title: String, time: String, span: String, sub: String, place: bool, progress: Option<f32>, join: Option<usize> },
    Divider { label: String, date: String },
    Done { title: String, sub: String },
}

impl Item {
    fn height(&self) -> f32 {
        match self {
            Item::AllDay { .. } => 34.0,
            Item::Event { progress: Some(_), .. } => 70.0,
            Item::Event { .. } => 50.0,
            Item::Divider { .. } => 38.0,
            Item::Done { .. } => 52.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub title: String,
    pub sub: String,
    pub button: &'static str,
    pub hit: CalBtn,
    /// The sign-in expired (rose) rather than a plain notice.
    pub alarm: bool,
    pub offline: bool,
}

/// Everything the tab shows, from one snapshot at one moment.
#[derive(Clone, Default)]
pub struct Page {
    pub kind: Kind,
    /// The "Disconnect?" question is up over the account screen.
    pub confirm: bool,
    pub banner: Option<Banner>,
    pub items: Vec<Item>,
    pub snap: Snapshot,
    pub now: i64,
    /// The heads-up setting, in minutes (0 = off); the caller fills it in.
    pub heads: u32,
}

impl Page {
    pub fn build(snap: &Snapshot, screen: Screen, now: i64) -> Page {
        let items = if matches!(snap.auth, Auth::Connected | Auth::Expired) { items_of(snap, now) } else { Vec::new() };
        let kind = match &snap.auth {
            Auth::Out => Kind::Connect,
            Auth::Waiting => Kind::Waiting,
            Auth::Denied => Kind::Denied,
            Auth::TimedOut => Kind::TimedOut,
            Auth::NoNet => Kind::NoNet,
            Auth::Failed(_) => Kind::Failed,
            Auth::Connected | Auth::Expired if screen == Screen::Heads => Kind::Heads,
            Auth::Connected | Auth::Expired if screen != Screen::Main => Kind::Account,
            Auth::Connected | Auth::Expired if snap.fetched.is_none() && snap.loading => Kind::Skeleton,
            Auth::Connected | Auth::Expired if items.is_empty() && snap.fetched.is_some() => Kind::Empty,
            Auth::Connected | Auth::Expired => Kind::List,
        };
        let since = snap.fetched.map(|f| gcal::ago(now - f));
        let banner = match (&snap.auth, &snap.problem) {
            (Auth::Expired, _) => Some(Banner {
                title: "Google sign-in expired".into(),
                sub: match &since {
                    Some(a) => format!("Showing events from {a}. Reconnect to update."),
                    None => "Reconnect to update.".into(),
                },
                button: "Reconnect",
                hit: CalBtn::Connect,
                alarm: true,
                offline: false,
            }),
            (Auth::Connected, Some(p)) => Some(Banner { title: "Couldn't update".into(), sub: format!("Google said: {p}"), button: "Retry", hit: CalBtn::Retry, alarm: false, offline: false }),
            (Auth::Connected, None) if snap.offline => Some(Banner {
                title: "You're offline".into(),
                sub: since.map_or_else(|| "Can't reach Google.".into(), |a| format!("Showing events from {a}.")),
                button: "Retry",
                hit: CalBtn::Retry,
                alarm: false,
                offline: true,
            }),
            _ => None,
        };
        Page { kind, confirm: screen == Screen::Confirm, banner: banner.filter(|_| matches!(kind, Kind::List | Kind::Empty | Kind::Skeleton)), items, snap: snap.clone(), now, heads: 10 }
    }

    fn list_top(&self) -> f32 {
        LIST_Y + if self.banner.is_some() { BANNER_H + 8.0 } else { 0.0 }
    }

    fn content_h(&self) -> f32 {
        self.items.iter().map(Item::height).sum()
    }

    /// How far the list can scroll.
    pub fn max_scroll(&self) -> f32 {
        (self.content_h() - (LIST_BOTTOM - 2.0 - self.list_top())).max(0.0)
    }

    /// Each item's rectangle with the list scrolled by `scroll`.
    fn rows(&self, scroll: f32) -> Vec<RectF> {
        let mut y = self.list_top() - scroll;
        self.items
            .iter()
            .map(|i| {
                let r = at(PAD, y, W, i.height());
                y += i.height();
                r
            })
            .collect()
    }

    fn viewport(&self) -> RectF {
        at(0.0, self.list_top(), EXPANDED_W, LIST_BOTTOM - self.list_top())
    }

    /// Events hidden (wholly or partly) below the visible list.
    fn more(&self, scroll: f32) -> usize {
        let vp = self.viewport();
        let rows = self.rows(scroll);
        self.items.iter().zip(&rows).filter(|(i, r)| matches!(i, Item::Event { .. } | Item::AllDay { .. }) && r.b > vp.b + 1.0).count()
    }
}

fn items_of(snap: &Snapshot, now: i64) -> Vec<Item> {
    let today = gcal::local_day(now);
    let mut items = Vec::new();
    let mut tomorrow_started = false;
    for (day, i) in gcal::by_day(&snap.events, now) {
        if day == 1 && !tomorrow_started {
            tomorrow_started = true;
            if items.is_empty() {
                let e = &snap.events[i];
                let at = if e.all_day { String::new() } else { format!(" {}", gcal::hhmm(gcal::local_parts(e.start).1)) };
                items.push(Item::Done { title: "Nothing else today".into(), sub: format!("Next up: {}, tomorrow{at}", e.title) });
            }
            items.push(Item::Divider { label: "Tomorrow".into(), date: gcal::day_label(today + 1) });
        }
        let e = &snap.events[i];
        if e.all_day {
            items.push(Item::AllDay { title: e.title.clone() });
            continue;
        }
        let current = e.start <= now && now < e.end;
        let tail = if !e.place.is_empty() { e.place.clone() } else { e.join.as_ref().map_or(String::new(), |j| j.service.label().to_string()) };
        let sub = if current {
            let left = gcal::duration(((e.end - now) + 59) / 60);
            let mut s = format!("Now \u{00B7} ends in {left}");
            if !tail.is_empty() {
                s += &format!(" \u{00B7} {tail}");
            }
            s
        } else if let Some(j) = &e.join {
            j.service.label().to_string()
        } else {
            e.place.clone()
        };
        items.push(Item::Event {
            title: e.title.clone(),
            time: gcal::hhmm(gcal::local_parts(e.start).1),
            span: gcal::duration(((e.end - e.start) / 60).max(1)),
            sub,
            place: !current && e.join.is_none() && !e.place.is_empty(),
            progress: current.then(|| ((now - e.start) as f32 / (e.end - e.start).max(1) as f32).clamp(0.0, 1.0)),
            join: e.join.as_ref().map(|_| i),
        });
    }
    items
}

// ---------------------------------------------------------------- where things are

fn card() -> RectF {
    at(PAD, 57.0, W, 345.0)
}

fn btn(l: f32, t: f32, w: f32, h: f32) -> RectF {
    at(l, t, w, h)
}

/// The two buttons of a failure screen, side by side and centred.
fn pair(w1: f32, w2: f32, top: f32) -> (RectF, RectF) {
    let l = (EXPANDED_W - (w1 + 8.0 + w2)) / 2.0;
    (btn(l, top, w1, 37.0), btn(l + w1 + 8.0, top, w2, 37.0))
}

fn connect_btn() -> RectF {
    btn(120.0, 216.0, 200.0, 41.0)
}

fn waiting_btns() -> (RectF, RectF) {
    pair(70.0, 164.0, 282.0)
}

/// The failure screens' buttons: the first is always "Try again".
fn failure_btns(kind: Kind) -> (RectF, Option<RectF>) {
    match kind {
        Kind::NoNet => (btn(169.0, 270.0, 102.0, 37.0), None),
        Kind::Failed => {
            let (a, b) = pair(102.0, 112.0, 270.0);
            (a, Some(b))
        }
        _ => {
            let (a, b) = pair(102.0, 84.0, 270.0);
            (a, Some(b))
        }
    }
}

fn refresh_btn() -> RectF {
    btn(344.0, HEAD_CY - 14.0, 28.0, 28.0)
}

fn avatar_btn() -> RectF {
    btn(390.0, HEAD_CY - 14.0, 28.0, 28.0)
}

fn banner_rect() -> RectF {
    btn(PAD, LIST_Y + 3.0, W, BANNER_H)
}

fn banner_btn(b: &Banner) -> RectF {
    let w = if b.hit == CalBtn::Connect { 80.0 } else { 61.0 };
    let r = banner_rect();
    RectF { l: r.r - 6.0 - w, t: r.t + 5.0, r: r.r - 6.0, b: r.b - 5.0 }
}

fn empty_btn() -> RectF {
    btn(130.0, 291.0, 180.0, 38.0)
}

fn join_btn(row: RectF) -> RectF {
    RectF { l: row.r - 74.0, t: row.cy() - 17.0, r: row.r - 8.0, b: row.cy() + 17.0 }
}

fn more_btn(p: &Page) -> RectF {
    let _ = p;
    btn(EXPANDED_W / 2.0 - 48.0, LIST_BOTTOM - 42.0 - 2.0, 96.0, 34.0)
}

fn back_btn() -> RectF {
    btn(PAD, HEAD_CY - 18.6, 37.2, 37.2)
}

fn open_btn() -> RectF {
    btn(PAD, 318.0, W, 37.0)
}

fn disconnect_btn() -> RectF {
    btn(PAD, 362.0, W, 41.0)
}

/// The account page's heads-up row, and the heads-up page's control (four equal choices).
fn heads_row() -> RectF {
    btn(PAD, 259.0, W, 30.0)
}

fn heads_bar() -> RectF {
    btn(PAD, 112.0, W, 46.0)
}

const HEADS: [(u8, &str); 4] = [(0, "Off"), (5, "5 min"), (10, "10 min"), (15, "15 min")];

fn heads_choice(k: usize) -> RectF {
    let b = heads_bar();
    let w = (b.w() - 8.0) / 4.0;
    RectF { l: b.l + 4.0 + k as f32 * w, t: b.t + 4.0, r: b.l + 4.0 + (k + 1) as f32 * w, b: b.b - 4.0 }
}

fn peek_join(pill: RectF) -> RectF {
    RectF { l: pill.cx() + CAL_PEEK_W / 2.0 - 12.0 - 66.0, t: pill.cy() - 15.0, r: pill.cx() + CAL_PEEK_W / 2.0 - 12.0, b: pill.cy() + 15.0 }
}

fn modal() -> RectF {
    btn(13.5, 195.0, 413.0, 211.0)
}

fn confirm_btn() -> RectF {
    btn(30.0, 304.0, 380.0, 41.0)
}

fn keep_btn() -> RectF {
    btn(30.0, 352.0, 380.0, 38.0)
}

/// The control under (x, y), if any (`None`: not on one).
pub fn hit(x: f32, y: f32, scroll: f32, p: &Page) -> Option<Hit> {
    let on = |r: RectF, b: CalBtn| r.contains(x, y).then_some(Hit::Cal(b));
    match p.kind {
        Kind::Connect => on(connect_btn(), CalBtn::Connect),
        Kind::Waiting => {
            let (cancel, reopen) = waiting_btns();
            on(cancel, CalBtn::Cancel).or_else(|| on(reopen, CalBtn::Reopen))
        }
        Kind::Denied | Kind::TimedOut | Kind::NoNet | Kind::Failed => {
            let (again, other) = failure_btns(p.kind);
            on(again, CalBtn::Connect).or_else(|| other.and_then(|r| on(r, if p.kind == Kind::Failed { CalBtn::Copy } else { CalBtn::NotNow })))
        }
        Kind::Account if p.confirm => on(confirm_btn(), CalBtn::Confirm).or_else(|| on(keep_btn(), CalBtn::Keep)),
        Kind::Account => on(back_btn(), CalBtn::Back).or_else(|| on(heads_row(), CalBtn::Heads)).or_else(|| on(open_btn(), CalBtn::Open)).or_else(|| on(disconnect_btn(), CalBtn::Disconnect)),
        Kind::Heads => on(back_btn(), CalBtn::Back).or_else(|| HEADS.iter().enumerate().find_map(|(k, (m, _))| on(heads_choice(k), CalBtn::Set(*m)))),
        Kind::Skeleton | Kind::Empty | Kind::List => {
            on(refresh_btn(), CalBtn::Refresh)
                .or_else(|| on(avatar_btn(), CalBtn::Account))
                .or_else(|| p.banner.as_ref().and_then(|b| on(banner_btn(b), b.hit)))
                .or_else(|| (p.kind == Kind::Empty).then(|| on(empty_btn(), CalBtn::Open)).flatten())
                .or_else(|| (p.kind == Kind::List && p.max_scroll() > scroll + 1.0 && p.more(scroll) > 0).then(|| on(more_btn(p), CalBtn::More)).flatten())
                .or_else(|| {
                    let vp = p.viewport();
                    if !vp.contains(x, y) {
                        return None;
                    }
                    p.rows(scroll).iter().zip(&p.items).find_map(|(row, item)| match item {
                        Item::Event { join: Some(i), .. } if join_btn(*row).contains(x, y) => Some(Hit::CalJoin(*i)),
                        _ => None,
                    })
                })
        }
    }
}

/// The collapsed pill's calendar capsule: the wait for the browser has an x, a peek with a call
/// link has Join, the confirmation has nothing to press.
pub fn pill_hit(pill: RectF, x: f32, y: f32, mode: Mode) -> Hit {
    match mode {
        Mode::Waiting if (RectF { l: pill.r - 40.0, t: pill.t, r: pill.r, b: pill.b }).contains(x, y) => Hit::Cal(CalBtn::Cancel),
        Mode::Peek { join: true, .. } if peek_join(pill).contains(x, y) => Hit::Cal(CalBtn::PeekJoin),
        _ => Hit::Pill,
    }
}

// ---------------------------------------------------------------- drawing

fn lit(r: &Renderer, fill: u32, hovered: bool) -> u32 {
    if hovered { mix(fill, r.pal.wash, 0.12) } else { fill }
}

/// `s` centred in `rect` in a left-aligned style.
fn ctext(r: &Renderer, s: &str, f: F, rect: RectF, c: u32, alpha: f32) {
    let w = r.text_w(f, s).min(rect.w());
    let l = rect.cx() - w / 2.0;
    r.text(s, f, RectF { l, t: rect.t, r: l + w + 4.0, b: rect.b }.d2d(), color(c, alpha));
}

/// A pill-shaped button; `icon` goes left of the label.
fn button(r: &Renderer, rect: RectF, icon: Option<char>, label: &str, fill: u32, ink: u32, hovered: bool, alpha: f32) {
    r.fill_rrect(rect.d2d(), rect.h() / 2.0, color(lit(r, fill, hovered), alpha));
    let tw = r.text_w(F::Seg, label);
    let (gap, iw) = if icon.is_some() { (8.0, 16.0) } else { (0.0, 0.0) };
    let l = rect.cx() - (iw + gap + tw) / 2.0;
    if let Some(g) = icon {
        r.glyph(g, F::Icon16, l + iw / 2.0, rect.cy(), color(ink, alpha));
    }
    r.text(label, F::Seg, RectF { l: l + iw + gap, t: rect.t, r: l + iw + gap + tw + 4.0, b: rect.b }.d2d(), color(ink, alpha));
}

fn primary(r: &Renderer, rect: RectF, icon: Option<char>, label: &str, hovered: bool, alpha: f32) {
    button(r, rect, icon, label, r.pal.cal, r.pal.ink, hovered, alpha);
}

fn secondary(r: &Renderer, rect: RectF, icon: Option<char>, label: &str, hovered: bool, alpha: f32) {
    button(r, rect, icon, label, r.pal.cap, r.pal.text, hovered, alpha);
}

/// A faint ring with a bright arc running round it.
fn spinner(r: &Renderer, cx: f32, cy: f32, rad: f32, clock: f32, alpha: f32) {
    let pal = r.pal;
    r.ring(cx, cy, rad, 2.0, color(mix(pal.body, pal.wash, 0.2), alpha));
    r.arc_from(cx, cy, rad, 2.0, color(pal.cal, alpha), (clock * 330.0) % 360.0, 90.0);
}

/// A round badge holding a glyph, tinted with `tint`.
fn disc(r: &Renderer, cx: f32, cy: f32, rad: f32, glyph: char, tint: u32, alpha: f32) {
    r.fill_circle(cx, cy, rad, color(mix(r.pal.body, tint, 0.16), alpha));
    r.glyph(glyph, if rad > 20.0 { F::Icon24 } else { F::Icon16 }, cx, cy, color(tint, alpha));
}

/// The wifi glyph with a slash through it.
fn offline_glyph(r: &Renderer, cx: f32, cy: f32, c: u32, alpha: f32) {
    r.glyph('\u{E701}', F::Icon16, cx, cy, color(c, alpha));
    r.line(cx - 7.0, cy + 7.0, cx + 7.0, cy - 7.0, color(c, alpha), 1.5);
}

/// `s` centred on the panel, its middle `cy` below the panel's top.
fn line(r: &Renderer, s: &str, f: F, cy: f32, c: u32, alpha: f32) {
    let p = exp();
    let w = r.text_w(f, s).min(W) + 4.0;
    r.text(s, f, RectF { l: p.cx() - w / 2.0, t: p.t + cy - 12.0, r: p.cx() + w / 2.0, b: p.t + cy + 12.0 }.d2d(), color(c, alpha));
}

pub fn draw(r: &Renderer, v: &View, alpha: f32) {
    let p = exp();
    let page = v.cal.page;
    match page.kind {
        Kind::Connect => draw_connect(r, v, alpha),
        Kind::Waiting => draw_waiting(r, v, page, alpha),
        Kind::Denied | Kind::TimedOut | Kind::NoNet | Kind::Failed => draw_failure(r, v, page, alpha),
        Kind::Account => draw_account(r, v, page, alpha),
        Kind::Heads => draw_heads(r, v, page, alpha),
        Kind::Skeleton | Kind::Empty | Kind::List => draw_main(r, v, page, alpha),
    }
    let cy = p.t + FOOTER_CY;
    pill::hline(r, p.t + FOOTER_SEP, alpha);
    draw_status(r, v, page, cy, alpha);
    pill::footer_keys(r, v, cy, alpha);
}

fn draw_status(r: &Renderer, v: &View, page: &Page, cy: f32, alpha: f32) {
    let pal = r.pal;
    let s = &page.snap;
    let ago = || s.fetched.map_or("Not updated yet".to_string(), |f| format!("Updated {}", gcal::ago(page.now - f)));
    enum Lead {
        None,
        Spin,
        Warn,
        Offline,
    }
    let (lead, text) = match page.kind {
        Kind::Connect | Kind::Denied | Kind::TimedOut | Kind::NoNet | Kind::Failed => (Lead::None, "Not connected".to_string()),
        Kind::Waiting => (Lead::Spin, "Waiting for Google".to_string()),
        Kind::Account | Kind::Heads if s.auth == Auth::Expired => (Lead::Warn, "Sign-in expired".to_string()),
        Kind::Account | Kind::Heads => (Lead::None, "Connected".to_string()),
        Kind::Skeleton => (Lead::Spin, "Loading events".to_string()),
        _ if s.loading => (Lead::Spin, "Updating".to_string()),
        _ if s.auth == Auth::Expired || s.problem.is_some() => (Lead::Warn, ago()),
        _ if s.offline => (Lead::Offline, ago()),
        _ => (Lead::None, ago()),
    };
    let p = exp();
    let mut x = p.l + 20.0;
    match lead {
        Lead::None => {}
        Lead::Spin => {
            spinner(r, p.l + 27.0, cy, 7.0, v.cal.clock, alpha);
            x = p.l + 44.0;
        }
        Lead::Warn => {
            r.glyph('\u{E7BA}', F::Icon14, p.l + 27.0, cy, color(pal.danger, alpha));
            x = p.l + 44.0;
        }
        Lead::Offline => {
            offline_glyph(r, p.l + 27.0, cy, pal.muted, alpha * 0.9);
            x = p.l + 44.0;
        }
    }
    let right = btn_pin().l - 8.0;
    r.text(&text, F::Hint, RectF { l: x, t: cy - 9.0, r: right, b: cy + 9.0 }.d2d(), color(pal.muted, alpha));
}

fn draw_connect(r: &Renderer, v: &View, alpha: f32) {
    let pal = r.pal;
    let (p, c) = (exp(), card());
    r.fill_rrect(c.d2d(), 17.0, color(pal.seg, alpha));
    disc(r, p.cx(), p.t + 120.0, 27.0, '\u{E787}', pal.cal, alpha);
    line(r, "See what\u{2019}s next", F::LeadC, 168.0, pal.text, alpha);
    line(r, "Show your next events here and join calls in one click.", F::Center, 197.0, pal.muted, alpha);
    primary(r, connect_btn(), Some('\u{E787}'), "Connect Google Calendar", v.hover == Hit::Cal(CalBtn::Connect), alpha);
    let note = "Opens your browser to sign in with Google";
    let nw = r.text_w(F::Hint, note) + 22.0;
    let nl = p.cx() - nw / 2.0;
    r.glyph('\u{E774}', F::Icon14, nl + 7.0, p.t + 273.0, color(pal.muted, alpha));
    r.text(note, F::Hint, RectF { l: nl + 22.0, t: p.t + 264.0, r: nl + nw + 12.0, b: p.t + 282.0 }.d2d(), color(pal.muted, alpha));
    let rows = [('\u{E7B3}', "Reads event titles, times, places and call links"), ('\u{E72E}', "Can't edit, add or delete anything"), ('\u{E7F4}', "Sign-in is kept on this PC")];
    for (k, (g, t)) in rows.into_iter().enumerate() {
        let cy = p.t + 307.0 + k as f32 * 24.0;
        r.glyph(g, F::Icon14, p.l + 97.0, cy, color(pal.muted, alpha));
        r.text(t, F::Hint, RectF { l: p.l + 113.0, t: cy - 9.0, r: p.r - 20.0, b: cy + 9.0 }.d2d(), color(pal.text2, alpha));
    }
}

fn draw_waiting(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    r.fill_circle(p.cx(), p.t + 149.0, 30.0, color(mix(pal.body, pal.cal, 0.16), alpha));
    spinner(r, p.cx(), p.t + 149.0, 25.0, v.cal.clock, alpha);
    r.glyph('\u{E774}', F::Icon24, p.cx(), p.t + 149.0, color(pal.cal, alpha));
    line(r, "Finish in your browser", F::LeadC, 200.0, pal.text, alpha);
    let body = ["Google opened in your normal browser, because it", "doesn't allow sign-in inside apps. Come back here", "when you're done."];
    for (k, t) in body.into_iter().enumerate() {
        line(r, t, F::Center, 229.0 + k as f32 * 17.0, pal.muted, alpha);
    }
    let (cancel, reopen) = waiting_btns();
    secondary(r, cancel, None, "Cancel", v.hover == Hit::Cal(CalBtn::Cancel), alpha);
    secondary(r, reopen, Some('\u{E8A7}'), "Open browser again", v.hover == Hit::Cal(CalBtn::Reopen), alpha);
    let left = (page.snap.wait_until - page.now).max(0);
    line(r, &format!("Notch stops waiting in {}:{:02}", left / 60, left % 60), F::Hint, 335.0, pal.muted, alpha);
}

fn draw_failure(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    let (title, body, foot): (&str, &[&str], String) = match &page.snap.auth {
        Auth::Denied => ("Access wasn\u{2019}t allowed", &["You chose Deny in Google, so Notch read nothing from", "your calendar. You can try again whenever you like."], "Google said: access_denied".into()),
        Auth::TimedOut => ("Sign-in didn\u{2019}t finish", &["The browser was closed, or 5 minutes passed. Nothing", "was saved. You can try again whenever you like."], String::new()),
        Auth::NoNet => ("Can\u{2019}t reach Google", &["Check your connection, then try again."], String::new()),
        _ => ("Google sign-in failed", &["Google sent back an error. Try again. If it keeps", "happening, copy the details."], String::new()),
    };
    if page.kind == Kind::NoNet {
        r.fill_circle(p.cx(), p.t + 157.0, 27.0, color(mix(pal.body, pal.muted, 0.16), alpha));
        offline_glyph(r, p.cx(), p.t + 157.0, pal.muted, alpha);
    } else {
        disc(r, p.cx(), p.t + 157.0, 27.0, '\u{E7BA}', pal.danger, alpha);
    }
    line(r, title, F::LeadC, 206.0, pal.text, alpha);
    for (k, t) in body.iter().enumerate() {
        line(r, t, F::Center, 235.0 + k as f32 * 16.0, pal.muted, alpha);
    }
    let (again, other) = failure_btns(page.kind);
    primary(r, again, Some('\u{E72C}'), "Try again", v.hover == Hit::Cal(CalBtn::Connect), alpha);
    if let Some(o) = other {
        let (label, which) = if page.kind == Kind::Failed { ("Copy details", CalBtn::Copy) } else { ("Not now", CalBtn::NotNow) };
        secondary(r, o, None, label, v.hover == Hit::Cal(which), alpha);
    }
    line(r, &foot, F::Hint, 323.0, pal.muted, alpha);
}

fn initial(s: &Snapshot) -> String {
    let a = &s.account;
    [&a.name, &a.email].iter().find_map(|t| t.chars().next()).map_or("?".to_string(), |c| c.to_uppercase().to_string())
}

fn avatar(r: &Renderer, rect: RectF, s: &Snapshot, hovered: bool, alpha: f32) {
    r.fill_circle(rect.cx(), rect.cy(), rect.w() / 2.0, color(lit(r, r.pal.cap, hovered), alpha));
    let t = initial(s);
    ctext(r, &t, F::Seg, rect, r.pal.text, alpha);
}

fn draw_main(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    // "Today  Thu 26 Nov", refresh, and who is signed in
    let today = gcal::day_label(gcal::local_day(page.now));
    r.text("Today", F::Lead, RectF { l: p.l + 24.0, t: p.t + HEAD_CY - 14.0, r: p.l + 90.0, b: p.t + HEAD_CY + 14.0 }.d2d(), color(pal.text, alpha));
    let tw = r.text_w(F::Lead, "Today");
    r.text(&today, F::Tab, RectF { l: p.l + 24.0 + tw + 10.0, t: p.t + HEAD_CY - 10.0, r: p.l + 300.0, b: p.t + HEAD_CY + 10.0 }.d2d(), color(pal.muted, alpha));
    let rf = refresh_btn();
    let on = v.hover == Hit::Cal(CalBtn::Refresh);
    if on {
        r.fill_circle(rf.cx(), rf.cy(), 14.0, color(pal.wash, 0.07 * alpha));
    }
    let busy = page.snap.loading;
    r.glyph('\u{E72C}', F::Icon16, rf.cx(), rf.cy(), color(if busy { pal.cal } else if on { pal.text } else { pal.muted }, alpha));
    avatar(r, avatar_btn(), &page.snap, v.hover == Hit::Cal(CalBtn::Account), alpha);

    if let Some(b) = &page.banner {
        draw_banner(r, v, b, alpha);
    }
    match page.kind {
        Kind::Skeleton => draw_skeleton(r, page, alpha),
        Kind::Empty => draw_empty(r, v, alpha),
        _ => draw_list(r, v, page, alpha),
    }
}

fn draw_banner(r: &Renderer, v: &View, b: &Banner, alpha: f32) {
    let pal = r.pal;
    let rect = banner_rect();
    let tint = if b.alarm { pal.danger } else { pal.muted };
    r.fill_rrect(rect.d2d(), 16.0, color(if b.alarm { mix(pal.body, pal.danger, 0.14) } else { pal.seg }, alpha));
    let (ix, cy) = (rect.l + 24.0, rect.cy());
    if b.offline {
        offline_glyph(r, ix, cy, pal.muted, alpha);
    } else {
        r.glyph('\u{E7BA}', F::Icon16, ix, cy, color(tint, alpha));
    }
    let bb = banner_btn(b);
    let text_r = bb.l - 8.0;
    r.text(&b.title, F::Seg, RectF { l: rect.l + 44.0, t: rect.t + 5.0, r: text_r, b: rect.t + 24.0 }.d2d(), color(pal.text, alpha));
    r.text(&b.sub, F::Small, RectF { l: rect.l + 44.0, t: rect.t + 24.0, r: text_r, b: rect.t + 43.0 }.d2d(), color(pal.muted, alpha));
    let hov = v.hover == Hit::Cal(b.hit);
    if b.alarm {
        button(r, bb, None, b.button, mix(pal.danger, 0xFFFFFF, 0.3), 0x2A0F0A, hov, alpha);
    } else {
        secondary(r, bb, None, b.button, hov, alpha);
    }
}

fn draw_skeleton(r: &Renderer, page: &Page, alpha: f32) {
    let pal = r.pal;
    let top = page.list_top() + 12.0;
    let bar = |l: f32, y: f32, w: f32, h: f32| r.fill_rrect(at(l, y, w, h).d2d(), h / 2.0, color(mix(pal.body, pal.wash, 0.08), alpha));
    for k in 0..6 {
        let y = top + k as f32 * 49.0;
        bar(24.0, y, 30.0, 11.0);
        bar(24.0, y + 16.0, 20.0, 8.0);
        bar(78.0, y, [196.0, 160.0, 240.0, 190.0, 205.0, 172.0][k], 11.0);
        bar(78.0, y + 16.0, [122.0, 100.0, 133.0, 117.0, 104.0, 124.0][k], 8.0);
    }
}

fn draw_empty(r: &Renderer, v: &View, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    r.fill_rrect(at(PAD, 101.0, W, 301.0).d2d(), 17.0, color(pal.seg, alpha));
    r.fill_circle(p.cx(), p.t + 198.0, 26.0, color(mix(pal.seg, pal.wash, 0.08), alpha));
    r.glyph('\u{E787}', F::Icon24, p.cx(), p.t + 198.0, color(pal.muted, alpha));
    line(r, "Nothing coming up", F::LeadC, 244.0, pal.text, alpha);
    line(r, "No events today or tomorrow.", F::Center, 273.0, pal.muted, alpha);
    secondary(r, empty_btn(), Some('\u{E8A7}'), "Open Google Calendar", v.hover == Hit::Cal(CalBtn::Open), alpha);
}

fn draw_list(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let vp = page.viewport();
    let rows = page.rows(v.scroll);
    r.push_clip(vp.d2d());
    for (item, row) in page.items.iter().zip(&rows) {
        if row.b < vp.t || row.t > vp.b {
            continue;
        }
        match item {
            Item::AllDay { title } => {
                r.text("All day", F::Seg, RectF { l: row.l + 7.0, t: row.t, r: row.l + 66.0, b: row.b }.d2d(), color(pal.text, alpha));
                r.text(title, F::Seg, RectF { l: row.l + 65.0, t: row.t, r: row.r - 8.0, b: row.b }.d2d(), color(pal.text, alpha));
            }
            Item::Divider { label, date } => {
                let y = row.cy() + 2.0;
                r.text(label, F::Seg, RectF { l: row.l + 7.0, t: y - 10.0, r: row.l + 120.0, b: y + 10.0 }.d2d(), color(pal.text2, alpha));
                let lw = r.text_w(F::Seg, label);
                r.text(date, F::Tab, RectF { l: row.l + 7.0 + lw + 8.0, t: y - 10.0, r: row.l + 220.0, b: y + 10.0 }.d2d(), color(pal.muted, alpha));
                let dw = r.text_w(F::Tab, date);
                r.fill_rect(RectF { l: row.l + 7.0 + lw + 8.0 + dw + 12.0, t: y, r: row.r - 8.0, b: y + 1.0 }.d2d(), color(pal.rule, alpha));
            }
            Item::Done { title, sub } => {
                let c = RectF { l: row.l + 7.0, t: row.cy() - 15.0, r: row.l + 37.0, b: row.cy() + 15.0 };
                r.fill_circle(c.cx(), c.cy(), 15.0, color(mix(pal.body, pal.cal, 0.16), alpha));
                r.glyph('\u{E73E}', F::Icon14, c.cx(), c.cy(), color(pal.cal, alpha));
                r.text(title, F::Seg, RectF { l: row.l + 48.0, t: row.cy() - 17.0, r: row.r - 8.0, b: row.cy() }.d2d(), color(pal.text, alpha));
                r.text(sub, F::Hint, RectF { l: row.l + 48.0, t: row.cy(), r: row.r - 8.0, b: row.cy() + 17.0 }.d2d(), color(pal.muted, alpha));
            }
            Item::Event { title, time, span, sub, place, progress, join } => {
                draw_event(r, v, *row, title, time, span, sub, *place, *progress, *join, alpha);
            }
        }
    }
    r.pop_clip();

    // a soft edge and a button for what is below
    let more = page.more(v.scroll);
    if more > 0 && v.scroll < page.max_scroll() - 1.0 {
        let b = more_btn(page);
        r.fill_rect(RectF { l: vp.l, t: vp.b - 54.0, r: vp.r, b: vp.b }.d2d(), color(pal.body, 0.72 * alpha));
        r.fill_rrect(b.d2d(), b.h() / 2.0, color(lit(r, pal.cap, v.hover == Hit::Cal(CalBtn::More)), alpha));
        let t = format!("{more} more");
        let tw = r.text_w(F::Seg, &t);
        r.glyph('\u{E70D}', F::Icon12, b.cx() - tw / 2.0 - 9.0, b.cy(), color(pal.text, alpha));
        r.text(&t, F::Seg, RectF { l: b.cx() - tw / 2.0 + 4.0, t: b.t, r: b.r, b: b.b }.d2d(), color(pal.text, alpha));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_event(r: &Renderer, v: &View, row: RectF, title: &str, time: &str, span: &str, sub: &str, place: bool, progress: Option<f32>, join: Option<usize>, alpha: f32) {
    let pal = r.pal;
    if progress.is_some() {
        // the running event: a lime edge on the left and a faint lime fill
        r.push_clip(RectF { l: row.l, t: row.t, r: row.l + 22.0, b: row.b }.d2d());
        r.fill_rrect(row.d2d(), 16.0, color(pal.cal, alpha));
        r.pop_clip();
        r.fill_rrect(RectF { l: row.l + 3.0, ..row }.d2d(), 15.0, color(mix(pal.body, pal.cal, 0.17), alpha));
    }
    let top = if progress.is_some() { row.t + 18.0 } else { row.cy() - 8.0 };
    let top = if sub.is_empty() && progress.is_none() { row.cy() - 1.0 } else { top };
    r.text(time, F::Seg, RectF { l: row.l + 14.0, t: top - 10.0, r: row.l + 70.0, b: top + 10.0 }.d2d(), color(pal.text, alpha));
    r.text(span, F::Hint, RectF { l: row.l + 14.0, t: top + 7.0, r: row.l + 70.0, b: top + 25.0 }.d2d(), color(pal.muted, alpha));
    let right = if join.is_some() { join_btn(row).l - 10.0 } else { row.r - 8.0 };
    let tx = row.l + 71.0;
    r.text(title, F::Seg, RectF { l: tx, t: top - 10.0, r: right, b: top + 10.0 }.d2d(), color(pal.text, alpha));
    let sx = if place {
        r.glyph('\u{E707}', F::Icon12, tx + 6.0, top + 16.0, color(pal.muted, alpha));
        tx + 17.0
    } else {
        tx
    };
    r.text(sub, F::Hint, RectF { l: sx, t: top + 7.0, r: right, b: top + 25.0 }.d2d(), color(pal.muted, alpha));
    if let Some(f) = progress {
        let bar = RectF { l: tx, t: row.b - 15.0, r: right.min(row.r - 16.0), b: row.b - 11.0 };
        r.fill_rrect(bar.d2d(), 2.0, color(pal.wash, 0.12 * alpha));
        r.fill_rrect(RectF { r: bar.l + bar.w() * f, ..bar }.d2d(), 2.0, color(pal.cal, alpha));
    }
    if join.is_some() {
        let jb = join_btn(row);
        let hov = join.is_some_and(|i| v.hover == Hit::CalJoin(i));
        let fill = if progress.is_some() { mix(pal.body, pal.cal, 0.12) } else { pal.cap };
        button(r, jb, Some('\u{E714}'), "Join", fill, pal.text, hov, alpha);
    }
}

fn draw_account(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    let s = &page.snap;
    let b = back_btn();
    r.fill_circle(b.cx(), b.cy(), b.w() / 2.0, color(lit(r, pal.cap, v.hover == Hit::Cal(CalBtn::Back)), alpha));
    r.glyph('\u{E72B}', F::Icon14, b.cx(), b.cy(), color(pal.text, alpha));
    r.text("Google Calendar", F::Lead, RectF { l: p.l + 64.0, t: p.t + HEAD_CY - 14.0, r: p.l + 300.0, b: p.t + HEAD_CY + 14.0 }.d2d(), color(pal.text, alpha));
    let (chip_text, tint, glyph) = if s.auth == Auth::Expired { ("Expired", pal.danger, '\u{E7BA}') } else { ("Connected", pal.cal, '\u{E73E}') };
    let chip = btn(327.0, 63.0, 95.0, 27.0);
    r.fill_rrect(chip.d2d(), 13.5, color(mix(pal.body, tint, 0.16), alpha));
    r.glyph(glyph, F::Icon12, chip.l + 14.0, chip.cy(), color(tint, alpha));
    r.text(chip_text, F::Hint, RectF { l: chip.l + 26.0, ..chip }.d2d(), color(tint, alpha));

    let card = btn(PAD, 101.0, W, 61.0);
    r.fill_rrect(card.d2d(), 16.0, color(pal.seg, alpha));
    let av = RectF { l: card.l + 14.0, t: card.cy() - 18.6, r: card.l + 51.2, b: card.cy() + 18.6 };
    avatar(r, av, s, false, alpha);
    let name = if s.account.name.is_empty() { "Google account" } else { &s.account.name };
    r.text(name, F::Seg, RectF { l: av.r + 12.0, t: card.cy() - 19.0, r: card.r - 10.0, b: card.cy() }.d2d(), color(pal.text, alpha));
    r.text(&s.account.email, F::Hint, RectF { l: av.r + 12.0, t: card.cy(), r: card.r - 10.0, b: card.cy() + 19.0 }.d2d(), color(pal.muted, alpha));

    let updated = s.fetched.map_or("Not yet".to_string(), |f| gcal::ago(page.now - f));
    let rows = [("Access", "View events only".to_string()), ("Updated", updated), ("Refreshes", "On open, then every 15 min".to_string())];
    // the heads-up row opens its own page
    let hr = heads_row();
    let on = v.hover == Hit::Cal(CalBtn::Heads);
    if on {
        r.fill_rrect(hr.d2d(), 10.0, color(pal.wash, 0.05 * alpha));
    }
    r.text("Heads-up", F::Tab, RectF { l: p.l + 24.0, t: hr.t, r: p.l + 150.0, b: hr.b }.d2d(), color(pal.muted, alpha));
    let value = if page.heads == 0 { "Off".to_string() } else { format!("{} min before", page.heads) };
    let vw = r.text_w(F::Tab, &value);
    r.text(&value, F::Tab, RectF { l: p.r - 38.0 - vw - 2.0, t: hr.t, r: p.r - 32.0, b: hr.b }.d2d(), color(pal.text, alpha));
    r.glyph('\u{E76C}', F::Icon12, p.r - 26.0, hr.cy(), color(pal.muted, alpha));
    for (k, (label, value)) in rows.iter().enumerate() {
        let cy = p.t + 184.0 + k as f32 * 30.0;
        r.text(label, F::Tab, RectF { l: p.l + 24.0, t: cy - 10.0, r: p.l + 150.0, b: cy + 10.0 }.d2d(), color(pal.muted, alpha));
        let vw = r.text_w(F::Tab, value);
        r.text(value, F::Tab, RectF { l: p.r - 20.0 - vw - 2.0, t: cy - 10.0, r: p.r - 14.0, b: cy + 10.0 }.d2d(), color(pal.text, alpha));
    }
    secondary(r, open_btn(), Some('\u{E8A7}'), "Open Google Calendar", v.hover == Hit::Cal(CalBtn::Open), alpha);
    let d = disconnect_btn();
    let hov = v.hover == Hit::Cal(CalBtn::Disconnect);
    r.fill_rrect(d.d2d(), d.h() / 2.0, color(mix(pal.body, pal.danger, if hov { 0.14 } else { 0.0 }), alpha));
    r.stroke_rrect(d.inset(0.8).d2d(), d.h() / 2.0 - 0.8, color(mix(pal.body, pal.danger, 0.55), alpha), 1.5);
    ctext(r, "Disconnect", F::Seg, d, pal.danger, alpha);

    if page.confirm {
        let dim = RectF { l: p.l, t: p.t + 56.0, r: p.r, b: p.t + FOOTER_SEP - 1.0 };
        r.fill_rect(dim.d2d(), color(0x000000, 0.7 * alpha));
        let m = modal();
        r.fill_rrect(m.d2d(), 17.0, color(mix(pal.body, pal.wash, 0.07), alpha));
        r.stroke_rrect(m.inset(0.5).d2d(), 16.5, color(pal.wash, 0.09 * alpha), 1.0);
        r.text("Disconnect Google Calendar?", F::Lead, RectF { l: m.l + 17.0, t: m.t + 14.0, r: m.r - 12.0, b: m.t + 42.0 }.d2d(), color(pal.text, alpha));
        let body = ["Notch signs out of Google and deletes the events", "saved on this PC. Your Google account and calendar", "are not changed."];
        for (k, t) in body.into_iter().enumerate() {
            r.text(t, F::Tab, RectF { l: m.l + 17.0, t: m.t + 46.0 + k as f32 * 17.0, r: m.r - 12.0, b: m.t + 63.0 + k as f32 * 17.0 }.d2d(), color(pal.muted, alpha));
        }
        button(r, confirm_btn(), None, "Disconnect", mix(pal.danger, 0xFFFFFF, 0.3), 0x2A0F0A, v.hover == Hit::Cal(CalBtn::Confirm), alpha);
        secondary(r, keep_btn(), None, "Keep connected", v.hover == Hit::Cal(CalBtn::Keep), alpha);
    }
}

fn draw_heads(r: &Renderer, v: &View, page: &Page, alpha: f32) {
    let pal = r.pal;
    let p = exp();
    let b = back_btn();
    r.fill_circle(b.cx(), b.cy(), b.w() / 2.0, color(lit(r, pal.cap, v.hover == Hit::Cal(CalBtn::Back)), alpha));
    r.glyph('\u{E72B}', F::Icon14, b.cx(), b.cy(), color(pal.text, alpha));
    r.text("Heads-up", F::Lead, RectF { l: p.l + 64.0, t: p.t + HEAD_CY - 14.0, r: p.l + 300.0, b: p.t + HEAD_CY + 14.0 }.d2d(), color(pal.text, alpha));
    let bar = heads_bar();
    r.fill_rrect(bar.d2d(), bar.h() / 2.0, color(pal.seg, alpha));
    for (k, (mins, label)) in HEADS.iter().enumerate() {
        let c = heads_choice(k);
        let (on, hov) = (u32::from(*mins) == page.heads, v.hover == Hit::Cal(CalBtn::Set(*mins)));
        if on {
            r.fill_rrect(c.d2d(), c.h() / 2.0, color(pal.cal, alpha));
        } else if hov {
            r.fill_rrect(c.d2d(), c.h() / 2.0, color(pal.wash, 0.07 * alpha));
        }
        ctext(r, label, F::Seg, c, if on { pal.ink } else if hov { pal.text } else { pal.text2 }, alpha);
    }
    let lines = ["A dot on the pill and a short peek before an", "event starts. Off turns both off."];
    for (k, t) in lines.into_iter().enumerate() {
        r.text(t, F::Tab, RectF { l: p.l + 24.0, t: p.t + 174.0 + k as f32 * 18.0, r: p.r - 20.0, b: p.t + 192.0 + k as f32 * 18.0 }.d2d(), color(pal.muted, alpha));
    }
}

/// The collapsed pill's capsule: the wait for the browser (spinner, text, x), then, for a few
/// seconds, "Calendar connected"; or a heads-up peek: the event, how soon, and Join.
pub fn draw_capsule(r: &Renderer, v: &View, pill: RectF) {
    let pal = r.pal;
    let mode = v.cal.mode;
    let target = match mode {
        Mode::Toast => CAL_TOAST_W,
        Mode::Waiting => CAL_W,
        Mode::Peek { .. } => CAL_PEEK_W,
    };
    let a = pill::smoothstep(0.55, 1.0, (pill.w() - COLLAPSED_W) / (target - COLLAPSED_W));
    if a < 0.02 {
        return;
    }
    r.push_clip(pill.d2d());
    let cy = pill.cy();
    let x = pill.cx() - target / 2.0;
    match mode {
        Mode::Toast => {
            r.fill_circle(x + 30.0, cy, 14.0, color(pal.cal, a));
            r.glyph('\u{E73E}', F::Icon14, x + 30.0, cy, color(pal.ink, a));
            r.text("Calendar connected", F::Seg, RectF { l: x + 54.0, t: pill.t, r: pill.r - 8.0, b: pill.b }.d2d(), color(pal.text, a));
        }
        Mode::Waiting => {
            r.fill_circle(x + 30.0, cy, 15.0, color(mix(pal.rest, pal.cal, 0.12), a));
            spinner(r, x + 30.0, cy, 11.0, v.cal.clock, a);
            r.text("Waiting for Google", F::Seg, RectF { l: x + 54.0, t: pill.t, r: pill.r - 40.0, b: pill.b }.d2d(), color(pal.text, a));
            let hov = v.hover == Hit::Cal(CalBtn::Cancel);
            let cx = x + target - 24.0;
            if hov {
                r.fill_circle(cx, cy, 13.0, color(pal.wash, 0.1 * a));
            }
            r.glyph('\u{E711}', F::Icon12, cx, cy, color(if hov { pal.text } else { pal.muted }, a));
        }
        Mode::Peek { join, now } => {
            let Some(pk) = &v.cal.peek else {
                r.pop_clip();
                return;
            };
            r.fill_circle(x + 27.0, cy, 16.0, color(pal.cal, a));
            r.glyph('\u{E787}', F::Icon14, x + 27.0, cy, color(pal.ink, a));
            let right = if join { peek_join(pill).l - 8.0 } else { pill.r - 16.0 };
            r.text(&pk.title, F::Seg, RectF { l: x + 52.0, t: cy - 18.0, r: right, b: cy }.d2d(), color(pal.text, a));
            r.text(&pk.sub, F::Hint, RectF { l: x + 52.0, t: cy, r: right, b: cy + 17.0 }.d2d(), color(pal.cal, a));
            if join {
                let hov = v.hover == Hit::Cal(CalBtn::PeekJoin);
                let (fill, ink) = if now { (pal.cal, pal.ink) } else { (pal.cap, pal.text) };
                let jb = peek_join(pill);
                r.fill_rrect(jb.d2d(), jb.h() / 2.0, color(lit(r, fill, hov), a));
                r.glyph('\u{E714}', F::Icon14, jb.l + 18.0, jb.cy(), color(ink, a));
                r.text("Join", F::Seg, RectF { l: jb.l + 32.0, t: jb.t, r: jb.r, b: jb.b }.d2d(), color(ink, a));
            }
        }
    }
    r.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcal::{Account, Event, Join, Service};

    fn snap(auth: Auth) -> Snapshot {
        Snapshot { auth, account: Account { name: "Ansh".into(), email: "a@example.com".into() }, ..Default::default() }
    }

    fn ev(title: &str, start: i64, end: i64) -> Event {
        Event { title: title.into(), start, end, all_day: false, place: String::new(), join: None }
    }

    fn connected(events: Vec<Event>, now: i64) -> Page {
        Page::build(&Snapshot { events, fetched: Some(now - 120), ..snap(Auth::Connected) }, Screen::Main, now)
    }

    #[test]
    fn each_state_gets_its_own_screen() {
        let k = |s: Snapshot, screen| Page::build(&s, screen, 1_000_000).kind;
        assert_eq!(k(snap(Auth::Out), Screen::Main), Kind::Connect);
        assert_eq!(k(snap(Auth::Waiting), Screen::Account), Kind::Waiting, "the wait outranks a stale account screen");
        assert_eq!((k(snap(Auth::Denied), Screen::Main), k(snap(Auth::TimedOut), Screen::Main), k(snap(Auth::NoNet), Screen::Main), k(snap(Auth::Failed("x".into())), Screen::Main)), (Kind::Denied, Kind::TimedOut, Kind::NoNet, Kind::Failed));
        assert_eq!(k(Snapshot { loading: true, ..snap(Auth::Connected) }, Screen::Main), Kind::Skeleton, "the first read, nothing to show yet");
        assert_eq!(k(Snapshot { fetched: Some(5), ..snap(Auth::Connected) }, Screen::Main), Kind::Empty);
        assert_eq!(k(Snapshot { offline: true, ..snap(Auth::Connected) }, Screen::Main), Kind::List, "never read and offline: no 'nothing coming up'");
        assert_eq!(k(snap(Auth::Connected), Screen::Account), Kind::Account);
        assert_eq!(k(snap(Auth::Expired), Screen::Account), Kind::Account);
        assert!(Page::build(&snap(Auth::Connected), Screen::Confirm, 0).confirm);
    }

    #[test]
    fn banners_say_what_is_wrong_and_only_on_the_list() {
        let now = 1_700_000_000;
        let b = |s: Snapshot| Page::build(&s, Screen::Main, now).banner;
        let expired = b(Snapshot { fetched: Some(now - 7200), ..snap(Auth::Expired) }).unwrap();
        assert_eq!((expired.title.as_str(), expired.sub.as_str(), expired.hit), ("Google sign-in expired", "Showing events from 2 h ago. Reconnect to update.", CalBtn::Connect));
        let offline = b(Snapshot { fetched: Some(now - 600), offline: true, ..snap(Auth::Connected) }).unwrap();
        assert_eq!((offline.title.as_str(), offline.sub.as_str(), offline.hit), ("You're offline", "Showing events from 10 min ago.", CalBtn::Retry));
        let problem = b(Snapshot { fetched: Some(now), problem: Some("accessNotConfigured".into()), ..snap(Auth::Connected) }).unwrap();
        assert_eq!(problem.sub, "Google said: accessNotConfigured");
        assert!(b(Snapshot { fetched: Some(now), ..snap(Auth::Connected) }).is_none());
        assert!(Page::build(&Snapshot { offline: true, ..snap(Auth::Connected) }, Screen::Account, now).banner.is_none(), "no banner on the account screen");
    }

    #[test]
    fn the_list_marks_the_running_event_and_adds_a_join_button_only_where_there_is_a_link() {
        let now = gcal::local_midnight(gcal::local_day(1_700_000_000)) + 10 * 3600 + 1200; // 10:20 local
        let mut running = ev("Design review", now - 1200, now + 1500);
        running.place = "Room 4B".into();
        let mut standup = ev("Standup", now + 2400, now + 4200);
        standup.join = Some(Join { service: Service::Meet, url: "https://meet.google.com/x".into() });
        let mut lunch = ev("Lunch", now + 9000, now + 12600);
        lunch.place = "Café 12".into();
        let p = connected(vec![running, standup, lunch], now);
        let Item::Event { sub, progress, join, time, span, .. } = &p.items[0] else { panic!("{:?}", p.items[0]) };
        assert_eq!((sub.as_str(), time.as_str(), span.as_str()), ("Now \u{00B7} ends in 25 min \u{00B7} Room 4B", "10:00", "45 min"));
        assert!((progress.unwrap() - 1200.0 / 2700.0).abs() < 0.001 && join.is_none());
        let Item::Event { sub, join, progress, place, .. } = &p.items[1] else { panic!() };
        assert_eq!((sub.as_str(), *join, *progress, *place), ("Google Meet", Some(1), None, false));
        let Item::Event { sub, join, place, .. } = &p.items[2] else { panic!() };
        assert_eq!((sub.as_str(), *join, *place), ("Café 12", None, true), "a place gets the pin icon");
    }

    #[test]
    fn a_day_with_nothing_left_says_so_and_names_the_next_event() {
        let now = gcal::local_midnight(gcal::local_day(1_700_000_000)) + 20 * 3600;
        let tomorrow = gcal::local_midnight(gcal::local_day(now) + 1) + 9 * 3600 + 1800;
        let p = connected(vec![ev("Planning", tomorrow, tomorrow + 3600)], now);
        assert_eq!(p.items[0], Item::Done { title: "Nothing else today".into(), sub: "Next up: Planning, tomorrow 09:30".into() });
        assert!(matches!(&p.items[1], Item::Divider { label, .. } if label == "Tomorrow"));
        assert!(matches!(&p.items[2], Item::Event { .. }));
        let busy = connected(vec![ev("Now", now - 60, now + 60), ev("Planning", tomorrow, tomorrow + 3600)], now);
        assert!(matches!(&busy.items[0], Item::Event { .. }) && matches!(&busy.items[1], Item::Divider { .. }), "no summary while today still has something");
    }

    #[test]
    fn every_button_is_found_where_it_is_and_the_screens_hold_only_their_own() {
        let c = |r: RectF| (r.cx(), r.cy());
        let p = Page::build(&snap(Auth::Out), Screen::Main, 0);
        let (x, y) = c(connect_btn());
        assert_eq!(hit(x, y, 0.0, &p), Some(Hit::Cal(CalBtn::Connect)));
        assert_eq!(hit(5.0, 5.0, 0.0, &p), None);
        let w = Page::build(&snap(Auth::Waiting), Screen::Main, 0);
        let (cancel, reopen) = waiting_btns();
        assert_eq!(hit(c(cancel).0, c(cancel).1, 0.0, &w), Some(Hit::Cal(CalBtn::Cancel)));
        assert_eq!(hit(c(reopen).0, c(reopen).1, 0.0, &w), Some(Hit::Cal(CalBtn::Reopen)));
        for (auth, second) in [(Auth::Denied, CalBtn::NotNow), (Auth::TimedOut, CalBtn::NotNow), (Auth::Failed("x".into()), CalBtn::Copy)] {
            let f = Page::build(&snap(auth), Screen::Main, 0);
            let (again, other) = failure_btns(f.kind);
            assert_eq!(hit(c(again).0, c(again).1, 0.0, &f), Some(Hit::Cal(CalBtn::Connect)));
            let o = other.unwrap();
            assert_eq!(hit(c(o).0, c(o).1, 0.0, &f), Some(Hit::Cal(second)));
            assert!(again.r < o.l && o.r <= exp().r - 20.0 && again.l >= exp().l + 20.0, "side by side inside the panel");
        }
        let n = Page::build(&snap(Auth::NoNet), Screen::Main, 0);
        assert!(failure_btns(n.kind).1.is_none(), "no connection: just Try again");
        let a = Page::build(&snap(Auth::Connected), Screen::Account, 0);
        for (r, b) in [(back_btn(), CalBtn::Back), (open_btn(), CalBtn::Open), (disconnect_btn(), CalBtn::Disconnect)] {
            assert_eq!(hit(c(r).0, c(r).1, 0.0, &a), Some(Hit::Cal(b)));
        }
        let q = Page::build(&snap(Auth::Connected), Screen::Confirm, 0);
        assert_eq!(hit(c(back_btn()).0, c(back_btn()).1, 0.0, &q), None, "the question covers the screen under it");
        assert_ne!(hit(c(disconnect_btn()).0, c(disconnect_btn()).1, 0.0, &q), Some(Hit::Cal(CalBtn::Disconnect)), "and what is under it cannot be pressed");
        assert_eq!(hit(c(confirm_btn()).0, c(confirm_btn()).1, 0.0, &q), Some(Hit::Cal(CalBtn::Confirm)));
        assert_eq!(hit(c(keep_btn()).0, c(keep_btn()).1, 0.0, &q), Some(Hit::Cal(CalBtn::Keep)));
        assert!(modal().b < exp().t + FOOTER_SEP && disconnect_btn().b < exp().t + FOOTER_SEP, "everything clears the footer");
    }

    #[test]
    fn the_list_scrolls_to_its_end_and_a_join_button_is_hit_where_it_is_drawn() {
        let now = gcal::local_midnight(gcal::local_day(1_700_000_000)) + 6 * 3600;
        let events: Vec<Event> = (0..12)
            .map(|k| Event { join: Some(Join { service: Service::Zoom, url: "https://zoom.us/j/1".into() }), ..ev(&format!("Call {k}"), now + 3600 * (k + 1), now + 3600 * (k + 1) + 1800) })
            .collect();
        let p = connected(events, now);
        let max = p.max_scroll();
        assert!(max > 0.0 && p.more(0.0) > 0 && p.more(max) == 0, "more than fits, and nothing hidden at the end");
        let rows = p.rows(0.0);
        assert!(rows[0].t >= exp().t + LIST_Y, "the list starts under the header row");
        let jb = join_btn(rows[0]);
        assert_eq!(hit(jb.cx(), jb.cy(), 0.0, &p), Some(Hit::CalJoin(0)));
        let below = rows.iter().position(|r| r.t > exp().t + LIST_BOTTOM).unwrap();
        let jb = join_btn(rows[below]);
        assert_eq!(hit(jb.cx(), jb.cy(), 0.0, &p), None, "a row scrolled out of view cannot be pressed");
        let more = more_btn(&p);
        assert_eq!(hit(more.cx(), more.cy(), 0.0, &p), Some(Hit::Cal(CalBtn::More)));
        assert_ne!(hit(more.cx(), more.cy(), max, &p), Some(Hit::Cal(CalBtn::More)), "no 'more' button at the end");
        let last = *p.rows(max).last().unwrap();
        assert!(last.b <= exp().t + LIST_BOTTOM, "the last row ends above the footer once scrolled to the end: {last:?}");
    }

    #[test]
    fn the_capsule_has_an_x_only_while_waiting() {
        let pill = pill_rect(CAL_W, PEEK_H);
        assert_eq!(pill_hit(pill, pill.r - 20.0, pill.cy(), Mode::Waiting), Hit::Cal(CalBtn::Cancel));
        assert_eq!(pill_hit(pill, pill.cx(), pill.cy(), Mode::Waiting), Hit::Pill);
        assert_eq!(pill_hit(pill, pill.r - 20.0, pill.cy(), Mode::Toast), Hit::Pill, "the confirmation has no x");
    }

    #[test]
    fn the_account_initial_falls_back_from_name_to_email() {
        assert_eq!(initial(&snap(Auth::Connected)), "A");
        let mut s = snap(Auth::Connected);
        s.account.name.clear();
        s.account.email = "zed@example.com".into();
        assert_eq!(initial(&s), "Z");
        s.account.email.clear();
        assert_eq!(initial(&s), "?");
    }

    #[test]
    fn the_heads_up_peek_says_how_soon_and_shows_the_place_only_when_there_is_no_join_button() {
        assert_eq!(peek_sub(false, 10, "Café 12", false), "in 10 min \u{00B7} Café 12");
        assert_eq!(peek_sub(false, 10, "Café 12", true), "in 10 min", "Join takes the room of the place");
        assert_eq!(peek_sub(true, 0, "", true), "starting now");
        assert_eq!(peek_sub(false, 0, "Room 4B", false), "starting now \u{00B7} Room 4B", "a late peek never says 'in 0 min'");
        assert_eq!(peek_sub(false, 5, "", false), "in 5 min");
    }

    #[test]
    fn the_peek_has_a_join_button_inside_the_capsule_only_when_the_event_has_a_link() {
        let pill = pill_rect(CAL_PEEK_W, PEEK_H);
        let j = peek_join(pill);
        assert!(j.l > pill.l + 150.0 && j.r < pill.r && j.t > pill.t && j.b < pill.b, "{j:?} inside {pill:?}");
        assert_eq!(pill_hit(pill, j.cx(), j.cy(), Mode::Peek { join: true, now: false }), Hit::Cal(CalBtn::PeekJoin));
        assert_eq!(pill_hit(pill, j.cx(), j.cy(), Mode::Peek { join: false, now: false }), Hit::Pill);
        assert_eq!(pill_hit(pill, pill.l + 20.0, pill.cy(), Mode::Peek { join: true, now: true }), Hit::Pill, "the rest of the capsule is not a button");
    }

    #[test]
    fn the_heads_up_page_has_one_choice_per_setting_and_the_account_page_a_row_that_opens_it() {
        let h = Page::build(&snap(Auth::Connected), Screen::Heads, 0);
        assert_eq!(h.kind, Kind::Heads);
        let c = |r: RectF| (r.cx(), r.cy());
        for (k, (mins, _)) in HEADS.iter().enumerate() {
            assert_eq!(hit(c(heads_choice(k)).0, c(heads_choice(k)).1, 0.0, &h), Some(Hit::Cal(CalBtn::Set(*mins))));
        }
        assert!((0..3).all(|k| heads_choice(k).r <= heads_choice(k + 1).l), "choices do not overlap");
        assert_eq!(hit(c(back_btn()).0, c(back_btn()).1, 0.0, &h), Some(Hit::Cal(CalBtn::Back)));
        let a = Page::build(&snap(Auth::Connected), Screen::Account, 0);
        assert_eq!(hit(c(heads_row()).0, c(heads_row()).1, 0.0, &a), Some(Hit::Cal(CalBtn::Heads)));
        assert!(heads_row().b < open_btn().t, "the row is above the buttons");
        assert_eq!(Page::build(&snap(Auth::Out), Screen::Heads, 0).kind, Kind::Connect, "no heads-up page without an account");
    }
}
