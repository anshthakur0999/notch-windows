//! Shared UI geometry (all values in DIPs, relative to the pill window's top-left).
//!
//! The window is sized to the fully expanded pill plus a small margin for spring overshoot;
//! the visible pill is drawn centred at the top of that area. All expanded-state layout is
//! expressed as offsets from the expanded pill's top-left corner (see `at`).

pub mod cal_tab;
pub mod clip_list;
pub mod devices_tab;
pub mod devices_view;
pub mod media_view;
pub mod notes_view;
pub mod pill;
pub mod shelf_view;
pub mod theme;
pub mod timer_view;

use crate::store::{ClipItem, Store};
use crate::timer::Phase;
use clip_list::ListLayout;
use notes_view::NoteTabs;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

pub const WIN_W: f32 = 480.0;
pub const WIN_H: f32 = 488.0;
pub const TOP: f32 = 6.0;

pub const COLLAPSED_W: f32 = 148.0;
pub const COLLAPSED_H: f32 = 34.0;
pub const EXPANDED_W: f32 = 440.0;
pub const EXPANDED_H: f32 = 456.0;
pub const RADIUS_OPEN: f32 = 26.0;

/// The copy-peek capsule (see `peek.rs`): its height and the range of widths it can take.
pub const PEEK_H: f32 = 46.0;
pub const PEEK_MIN_W: f32 = COLLAPSED_W + 24.0;
pub const PEEK_MAX_W: f32 = 340.0;
/// Room the copy-peek capsule adds on its right for the running timer.
pub const PEEK_TIMER_W: f32 = 96.0;

/// The collapsed pill can widen into a capsule for the timer: `Hover` (cursor on it while a timer
/// runs: notepad, pause/resume, time and clipboard buttons) and `TimesUp` (+5 min / Done).
pub const HOVER_W: f32 = 216.0;
/// The same capsule with a shelf button (while the shelf holds files).
pub const HOVER_SHELF_W: f32 = 240.0;
pub const TIMES_UP_W: f32 = 300.0;
/// The shelf's capsules: "Drop to shelf" while a file is dragged over the pill, and the short
/// "Added 3 files" toast after a drop.
pub const DROP_W: f32 = 196.0;
pub const ADDED_W: f32 = 212.0;
/// The "now playing" banner shown when the track changes.
pub const TRACK_W: f32 = 272.0;
/// The device card (see `devices_view`): the short capsule a ring sweeps round before it opens, the
/// card itself (with and without the "Use for audio" row), and the narrowest short notice.
pub const SPARK_W: f32 = 176.0;
pub const SPARK_H: f32 = 40.0;
pub const CARD_W: f32 = 340.0;
pub const CARD_H: f32 = 76.0;
pub const CARD_H_AUDIO: f32 = 130.0;
pub const NOTICE_H: f32 = 52.0;
pub const NOTICE_MIN_W: f32 = 200.0;

/// The resting pill grows when it carries more than one live item (see `shelf_view::draw_resting`):
/// timer and media, and those two plus the shelf. The pill is `COLLAPSED_W` otherwise.
pub const REST_TWO_W: f32 = 188.0;
pub const REST_THREE_W: f32 = 204.0;

pub fn rest_w(timer: bool, media: bool, shelf: bool) -> f32 {
    match (timer && media, shelf) {
        (true, true) => REST_THREE_W,
        (true, false) => REST_TWO_W,
        _ => COLLAPSED_W,
    }
}

/// Room added to the right of a resting pill that carries two or more chips (timer, media, shelf)
/// while the calendar dot is lit: their margins are only about 10, too tight for the dot. One chip
/// leaves plenty of room.
pub fn dot_slot(timer: bool, media: bool, shelf: bool, dot: bool) -> f32 {
    if dot && [timer, media, shelf].iter().filter(|b| **b).count() >= 2 { 16.0 } else { 0.0 }
}

/// The hover capsule's width: the timer's, with the media buttons added at the right, or the media
/// capsule (art, title, play) when no timer runs.
pub fn hover_w(timer: bool, shelf: bool, media: bool) -> f32 {
    let base = match (timer, media) {
        (true, false) => return if shelf { HOVER_SHELF_W } else { HOVER_W },
        (true, true) => 265.0,
        _ => 284.0,
    };
    base + if shelf { 40.0 } else { 0.0 }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capsule {
    None,
    Hover,
    TimesUp,
    Drop,
    Added,
    Track,
    /// A device connected, ran low or was switched to: the card (see `devices_view`).
    Device,
    /// The Calendar sign-in: waiting for the browser, then "connected" (see `cal_tab`).
    Calendar,
}

impl Capsule {
    /// The collapsed pill's shape. An alarm outranks everything; a file being dragged over the pill
    /// outranks the "Added" toast, and a device card the hover capsule (the card is an event, the
    /// hover capsule is only where the pointer rests); the hover capsule needs a timer that is still
    /// running (`hover` stays set after "Done") or media on show; and the track banner gives way to
    /// all of them.
    #[allow(clippy::too_many_arguments)]
    pub fn pick(open: bool, phase: Phase, hover: bool, drag: bool, toast: bool, media: bool, track: bool, device: bool) -> Capsule {
        match phase {
            _ if open => Capsule::None,
            Phase::Finished => Capsule::TimesUp,
            _ if drag => Capsule::Drop,
            _ if toast => Capsule::Added,
            _ if device => Capsule::Device,
            Phase::Running | Phase::Paused if hover => Capsule::Hover,
            _ if hover && media => Capsule::Hover,
            _ if track => Capsule::Track,
            _ => Capsule::None,
        }
    }
}

/// Which box of the timer form takes the typing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimerField {
    Time,
    Label,
}

/// The notepad's footer separator line and the vertical centre of its content (offsets from the
/// pill top). The clipboard tab has no footer: its list runs down to `LIST_BOTTOM`.
pub const FOOTER_SEP: f32 = 414.0;
pub const FOOTER_CY: f32 = 434.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Notes,
    Clipboard,
    Timer,
    Shelf,
    Media,
    Devices,
    Calendar,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Notes, Tab::Clipboard, Tab::Timer, Tab::Shelf, Tab::Media, Tab::Devices, Tab::Calendar];

    /// Calendar is only in builds made with the Google secret (the owner's own); public releases
    /// are built without it and have no Calendar tab.
    pub fn shown(self) -> bool {
        self != Tab::Calendar || crate::oauth::CLIENT_SECRET.is_some()
    }

    /// The tab after this one (the Tab key).
    pub fn next(self) -> Tab {
        let mut t = self;
        loop {
            t = Tab::ALL[(t as usize + 1) % Tab::ALL.len()];
            if t.shown() {
                return t;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    Pill,
    TabNotes,
    TabClip,
    /// The footer's "keep open" pin button.
    BtnPin,
    /// Header collapse chevron.
    BtnCollapse,
    Search,
    NoteTab(usize),
    /// The little x at the right end of a note tab (deletes the note).
    NoteClose(usize),
    NoteAdd,
    /// Clipboard rows are indexed by their position in the (filtered) list.
    Row(usize),
    RowPin(usize),
    RowDel(usize),
    /// The eye button of an image row (hover shows its preview card, click opens the image).
    RowEye(usize),
    TabTimer,
    /// The "set a time" form: the two boxes, a preset chip, and Start.
    TimerField,
    TimerLabel,
    TimerPreset(usize),
    TimerStart,
    /// While timing: stop (x), pause / resume, and "+1 min".
    TimerStop,
    TimerPause,
    TimerPlus,
    /// After the time ran out (panel or capsule): "Done" and "+5 min".
    TimerDone,
    TimerAdd5,
    /// The hover capsule: notepad and clipboard buttons, pause / resume ring, and the time.
    PeekNotes,
    PeekClip,
    PeekRing,
    PeekTime,
    /// The shelf: its tab, a tile (by position), "Clear", the "+" slot after the last tile (opens
    /// a file picker) and the shelf button of the hover capsule.
    TabShelf,
    ShelfTile(usize),
    ShelfSlot,
    ShelfClear,
    PeekShelf,
    /// Live media: its tab, previous / play-pause / next, the seek bar, and the visualizer switch.
    TabMedia,
    MediaPrev,
    MediaPlay,
    MediaNext,
    MediaSeek,
    MediaStyle,
    /// The hover capsule's art / title (opens the Media tab) and its play-pause button.
    PeekArt,
    PeekPlay,
    /// Devices: its tab, an audio output chip (by position; click makes it the default), Windows'
    /// Bluetooth settings (a button, or the link under a row that failed), and the device card's
    /// "Use for audio" and x.
    TabDevices,
    TabCalendar,
    /// The Calendar tab's buttons, and an event's Join button (by position in the events read).
    Cal(cal_tab::CalBtn),
    CalJoin(usize),
    OutputRow(usize),
    BtSettings,
    DeviceUse,
    DeviceClose,
    /// A connected device's Disconnect and an available device's Connect (by position in the list;
    /// "Try again" is the same button).
    DeviceDisconnect(usize),
    DeviceConnect(usize),
    /// "Add device" (a link, or the empty state's button) and "Turn on Bluetooth".
    AddOpen,
    BtOn,
    /// The Add screen: back, Stop / Search again, a nearby device's Pair (or Try again) and Cancel.
    AddBack,
    AddStop,
    AddPair(usize),
    AddCancel,
}

#[derive(Clone, Copy, Debug)]
pub struct RectF {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl RectF {
    pub fn w(&self) -> f32 {
        self.r - self.l
    }
    pub fn h(&self) -> f32 {
        self.b - self.t
    }
    pub fn cx(&self) -> f32 {
        (self.l + self.r) / 2.0
    }
    pub fn cy(&self) -> f32 {
        (self.t + self.b) / 2.0
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    pub fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.l, top: self.t, right: self.r, bottom: self.b }
    }
    pub fn inset(&self, d: f32) -> RectF {
        RectF { l: self.l + d, t: self.t + d, r: self.r - d, b: self.b - d }
    }
}

/// Visible pill rectangle for a given animated size.
pub fn pill_rect(w: f32, h: f32) -> RectF {
    let l = (WIN_W - w) / 2.0;
    RectF { l, t: TOP, r: l + w, b: TOP + h }
}

/// The fully expanded pill.
pub fn exp() -> RectF {
    pill_rect(EXPANDED_W, EXPANDED_H)
}

/// A rectangle given as an offset/size inside the expanded pill.
pub fn at(dx: f32, dy: f32, w: f32, h: f32) -> RectF {
    let p = exp();
    RectF { l: p.l + dx, t: p.t + dy, r: p.l + dx + w, b: p.t + dy + h }
}

// ---- header ----
/// The header's tab segments in tab order (notepad, clipboard, timer, shelf, media, devices,
/// calendar) and the track behind them.
pub struct Header {
    pub bg: RectF,
    pub seg: [RectF; 7],
}

impl Header {
    pub fn of(&self, t: Tab) -> RectF {
        self.seg[t as usize]
    }
}

/// The open tab shows its label and the others just their icon, so seven fit: the worst case is
/// Clipboard open with a timer running, and the track still ends before the collapse chevron. The
/// timer's segment stays wide while it shows a readout (wide enough for "1:24:58" next to the ring).
pub fn header(open: Tab, timer_on: bool) -> Header {
    let labelled = |t: Tab| match t {
        Tab::Notes => 96.0,
        Tab::Clipboard => 102.0,
        Tab::Timer => 83.0,
        Tab::Shelf => 78.0,
        Tab::Media => 84.0,
        Tab::Devices => 92.0,
        Tab::Calendar => 98.0,
    };
    const ICON_ONLY: f32 = 36.0;
    const GAP: f32 = 2.0;
    let mut x = 9.3;
    let seg = Tab::ALL.map(|t| {
        if !t.shown() {
            return at(x, 9.3, 0.0, 37.4); // zero width: takes no room and is never hit
        }
        let w =if t == open || (t == Tab::Timer && timer_on) { labelled(t) } else { ICON_ONLY };
        let r = at(x, 9.3, w, 37.4);
        x += w + GAP;
        r
    });
    Header { bg: at(6.0, 6.0, x - GAP + 3.3 - 6.0, 44.0), seg }
}
/// The "keep open" pin, in the footer just left of the "Esc to collapse" hint (which is about 125
/// wide, and sits 20 from the right edge).
pub fn btn_pin() -> RectF {
    at(EXPANDED_W - 20.0 - 126.0 - 8.0 - 30.0, FOOTER_CY - 15.0, 30.0, 30.0)
}
pub fn btn_collapse() -> RectF {
    at(400.0, 13.0, 30.0, 30.0)
}

// ---- clipboard tab ----
pub fn search_rect() -> RectF {
    at(9.3, 53.5, 421.4, 37.4)
}
/// Where the scrolling list is cut off at the bottom (offset from the pill top): just above the
/// footer rule.
pub const LIST_BOTTOM: f32 = FOOTER_SEP - 4.0;
/// Region the scrolling list is clipped to.
pub fn list_viewport() -> RectF {
    at(0.0, 94.0, EXPANDED_W, LIST_BOTTOM - 94.0)
}
/// Offset of the list's first entry from the top of the pill.
pub const LIST_TOP: f32 = 97.0;
/// Visible height available to list content.
pub const LIST_VIEW_H: f32 = LIST_BOTTOM - 2.0 - LIST_TOP;

// ---- notes tab ----
/// Where the native notepad window sits.
pub fn notes_rect() -> RectF {
    at(10.0, 104.0, EXPANDED_W - 20.0, FOOTER_SEP - 4.0 - 104.0)
}

/// True once the opening pill, at its animated size `w` x `h`, is big enough to hold the notepad
/// window: all four corners of `notes_rect()` are inside the pill's rounded outline.
///
/// The notepad is a native window on top of the pill, so it cannot grow with it; it is shown the
/// moment this turns true instead of waiting for the spring to settle. The spring looks finished
/// well before it is formally at rest (the last stretch is sub-pixel), and waiting for that left
/// the open panel blank for a third of a second.
pub fn pill_holds_notes(w: f32, h: f32) -> bool {
    /// Keep the window's corners this far inside the outline, so no sliver pokes out.
    const MARGIN: f32 = 2.0;
    let p = pill_rect(w, h);
    let r = pill::radius(h);
    let n = notes_rect();
    // The nearest point of the pill's straight-edged core (the rectangle inset by the radius):
    // a point is inside the rounded outline when it is no farther than `r` from that core.
    let core = p.inset(r);
    [(n.l, n.t), (n.r, n.t), (n.l, n.b), (n.r, n.b)].into_iter().all(|(x, y)| {
        if x < p.l + MARGIN || x > p.r - MARGIN || y < p.t + MARGIN || y > p.b - MARGIN {
            return false;
        }
        let dx = x - x.clamp(core.l, core.r);
        let dy = y - y.clamp(core.t, core.b);
        dx.hypot(dy) <= r - MARGIN
    })
}

pub struct HitCtx<'a> {
    pub w: f32,
    pub h: f32,
    pub expanded: bool,
    pub tab: Tab,
    pub scroll: f32,
    pub list: &'a ListLayout,
    pub tabs: &'a NoteTabs,
    pub timer: Phase,
    pub capsule: Capsule,
    /// Files on the shelf.
    pub shelf_n: usize,
    /// Something is playing (or paused) in a media app; and whether its player takes a seek and a skip each way.
    pub media: bool,
    pub seekable: bool,
    pub can_prev: bool,
    pub can_next: bool,
    /// What the Devices tab lists, and whether the device card on show has buttons.
    pub dev: devices_tab::Shape<'a>,
    pub card_buttons: bool,
    /// The Calendar tab's page, and what its capsule on the collapsed pill says (for hit-testing).
    pub cal: &'a cal_tab::Page,
    pub cal_mode: cal_tab::Mode,
}

pub fn hit_test(x: f32, y: f32, c: &HitCtx) -> Hit {
    let pill = pill_rect(c.w, c.h);
    if !pill.contains(x, y) {
        return Hit::None;
    }
    if !c.expanded {
        return match c.capsule {
            Capsule::None | Capsule::Drop | Capsule::Added | Capsule::Track => Hit::Pill,
            Capsule::Hover => timer_view::hover_hit(pill, x, y, c.shelf_n > 0, c.timer != Phase::Idle, c.media),
            Capsule::TimesUp => timer_view::times_up_hit(pill, x, y),
            Capsule::Device => devices_view::card_hit(pill, x, y, c.card_buttons),
            Capsule::Calendar => cal_tab::pill_hit(pill, x, y, c.cal_mode),
        };
    }
    let tabs = header(c.tab, c.timer != Phase::Idle);
    for (t, hit) in [
        (Tab::Notes, Hit::TabNotes),
        (Tab::Clipboard, Hit::TabClip),
        (Tab::Timer, Hit::TabTimer),
        (Tab::Shelf, Hit::TabShelf),
        (Tab::Media, Hit::TabMedia),
        (Tab::Devices, Hit::TabDevices),
        (Tab::Calendar, Hit::TabCalendar),
    ] {
        if tabs.of(t).contains(x, y) {
            return hit;
        }
    }
    if btn_pin().contains(x, y) {
        return Hit::BtnPin;
    }
    if btn_collapse().contains(x, y) {
        return Hit::BtnCollapse;
    }
    match c.tab {
        Tab::Clipboard => {
            if search_rect().contains(x, y) {
                return Hit::Search;
            }
            if let Some(hit) = clip_list::hit(x, y, c.scroll, c.list) {
                return hit;
            }
        }
        Tab::Notes => {
            if let Some(hit) = c.tabs.hit(x, y) {
                return hit;
            }
        }
        Tab::Timer => {
            if let Some(hit) = timer_view::hit(x, y, c.timer) {
                return hit;
            }
        }
        Tab::Shelf => {
            if let Some(hit) = shelf_view::hit(x, y, c.scroll, c.shelf_n) {
                return hit;
            }
        }
        Tab::Media => {
            if let Some(hit) = media_view::hit(x, y, c.media, c.seekable, c.can_prev, c.can_next) {
                return hit;
            }
        }
        Tab::Devices => {
            if let Some(hit) = devices_tab::hit(x, y, c.scroll, &c.dev) {
                return hit;
            }
        }
        Tab::Calendar => {
            if let Some(hit) = cal_tab::hit(x, y, c.scroll, c.cal) {
                return hit;
            }
        }
    }
    Hit::Pill
}

/// Everything the renderer needs for one frame. Built fresh per frame; borrows only.
pub struct View<'a> {
    pub w: f32,
    pub h: f32,
    pub tab: Tab,
    /// 0 to 1 as the tab's content fades in after a switch; 1 at rest.
    pub tab_fade: f32,
    pub hover: Hit,
    /// Highlighted clipboard row (the one under the pointer), by list position.
    pub sel: Option<usize>,
    /// Clipboard row whose preview card is showing, by list position.
    pub preview: Option<usize>,
    pub scroll: f32,
    pub items: &'a [ClipItem],
    pub store: &'a Store,
    pub list: &'a ListLayout,
    pub query: &'a str,
    /// The pill window has keyboard focus (so the search box shows a caret).
    pub focused: bool,
    pub paused: bool,
    /// "Keep open" pin is on.
    pub keep_open: bool,
    pub note_names: &'a [String],
    pub note_active: usize,
    pub note_tabs: &'a NoteTabs,
    pub renaming: Option<usize>,
    /// The copy peek, while the collapsed pill is showing one.
    pub peek: Option<PeekView<'a>>,
    /// Unix seconds, for "2 min ago" labels.
    pub now: u64,
    pub timer: TimerView<'a>,
    pub shelf: ShelfView<'a>,
    /// What is playing, if anything.
    pub media: Option<MediaView<'a>>,
    /// The Devices tab's lists, and the card on show on the collapsed pill.
    pub devices: DevicesView<'a>,
    pub card: Option<CardView<'a>>,
    pub cal: CalView<'a>,
}

/// What the Calendar tab and its capsule draw.
pub struct CalView<'a> {
    pub page: &'a cal_tab::Page,
    /// What the calendar capsule on the collapsed pill says (when `Capsule::Calendar` is up).
    pub mode: cal_tab::Mode,
    pub peek: Option<cal_tab::PeekData>,
    /// An event is about to start: the lime dot on the resting pill and on the Calendar tab.
    pub dot: bool,
    /// Seconds, for the ring that turns.
    pub clock: f32,
}

/// What the Devices tab and the device card draw.
pub struct DevicesView<'a> {
    pub shape: devices_tab::Shape<'a>,
    pub outputs: &'a [crate::audio::Output],
    /// Connected, and paired but not connected.
    pub conn: &'a [crate::devices::Device],
    pub avail: &'a [crate::devices::Device],
    /// The Add screen: what was found nearby, the code to type on the device that is pairing (if
    /// it shows one), and whether the search is still on.
    pub near: &'a [crate::pair::Nearby],
    pub code: Option<&'a str>,
    pub searching: bool,
    /// Seconds, for the rings that turn.
    pub clock: f32,
}

/// The device card on the collapsed pill: what it says, and how long ago it appeared (the ring
/// sweeps for the first 150 ms; `spark`: this card has that opening at all).
pub struct CardView<'a> {
    pub card: &'a devices_view::Card,
    pub age: f32,
    pub spark: bool,
}

/// What the live-media drawing needs this frame.
pub struct MediaView<'a> {
    pub track: &'a crate::media::Track,
    /// Bar heights (0..1): all zero while nothing is listening (paused, or the visualizer is off).
    pub levels: [f32; crate::viz::BANDS],
    /// The visualizer is switched on.
    pub bars_on: bool,
    /// While the seek bar is being dragged: how far along the pointer is (0..1), shown instead of the position.
    pub scrub: Option<f32>,
}

/// What the shelf's drawing needs this frame.
pub struct ShelfView<'a> {
    pub items: &'a [crate::shelf::Item],
    /// A file drag is over the pill.
    pub drag_over: bool,
    /// The "Added 3 files" toast: (files added, files on the shelf).
    pub toast: Option<(usize, usize)>,
}

/// What the timer's drawing needs this frame.
pub struct TimerView<'a> {
    pub phase: Phase,
    /// Whole seconds left, and the fraction of the run left (the ring).
    pub left: u64,
    pub frac: f32,
    /// The running timer's label, and the wall-clock time it ends ("10:31 pm").
    pub label: &'a str,
    pub ends: &'a str,
    /// The form: what is typed in the two boxes, what the time box means, and which box has the caret.
    pub input: &'a str,
    pub label_input: &'a str,
    pub parsed: Option<u64>,
    pub focus: TimerField,
    pub capsule: Capsule,
    /// Width the copy-peek capsule reserved on its right for the timer (0 = none).
    pub peek_slot: f32,
}

impl TimerView<'_> {
    /// Running or paused: the pill shows the time left.
    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Paused)
    }
}

/// What the renderer needs to draw the copy-peek capsule this frame.
pub struct PeekView<'a> {
    pub content: &'a crate::peek::Content,
    /// What the capsule showed before the last copy, while it cross-fades out.
    pub prev: Option<&'a crate::peek::Content>,
    pub look: crate::peek::Look,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Spring;

    #[test]
    fn the_hover_capsule_needs_a_running_timer_and_a_closed_panel() {
        use Phase::*;
        for (open, phase, hover, want) in [
            (false, Running, true, Capsule::Hover),
            (false, Paused, true, Capsule::Hover),
            (false, Running, false, Capsule::None),
            (false, Finished, true, Capsule::TimesUp), // an alarm outranks the pointer
            (false, Finished, false, Capsule::TimesUp),
            (false, Idle, true, Capsule::None),        // "Done" clicked with the pointer still on the pill
            (true, Running, true, Capsule::None),
            (true, Finished, false, Capsule::None),
        ] {
            assert_eq!(Capsule::pick(open, phase, hover, false, false, false, false, false), want, "open={open} {phase:?} hover={hover}");
        }
    }

    #[test]
    fn a_drag_over_the_pill_outranks_the_toast_and_the_hover_but_not_an_alarm() {
        use Phase::*;
        // (open, phase, hover, drag, toast, media, track)
        assert_eq!(Capsule::pick(false, Idle, false, true, false, false, false, false), Capsule::Drop);
        assert_eq!(Capsule::pick(false, Running, true, true, true, false, false, false), Capsule::Drop, "a drag beats the toast and the hover");
        assert_eq!(Capsule::pick(false, Idle, false, false, true, false, false, false), Capsule::Added);
        assert_eq!(Capsule::pick(false, Running, true, false, true, false, false, false), Capsule::Added, "the toast beats the hover");
        assert_eq!(Capsule::pick(false, Finished, false, true, true, true, true, false), Capsule::TimesUp, "an alarm beats everything");
        assert_eq!(Capsule::pick(true, Idle, false, true, true, true, true, false), Capsule::None, "the open panel has no capsule");
    }

    #[test]
    fn media_gets_a_hover_capsule_and_a_banner_that_gives_way_to_the_rest() {
        use Phase::*;
        assert_eq!(Capsule::pick(false, Idle, true, false, false, true, false, false), Capsule::Hover, "hovering with media on show");
        assert_eq!(Capsule::pick(false, Idle, true, false, false, false, false, false), Capsule::None, "nothing to show");
        assert_eq!(Capsule::pick(false, Idle, false, false, false, true, false, false), Capsule::None, "resting: just the chip");
        assert_eq!(Capsule::pick(false, Idle, false, false, false, true, true, false), Capsule::Track);
        assert_eq!(Capsule::pick(false, Idle, true, false, false, true, true, false), Capsule::Hover, "the pointer beats the banner");
        assert_eq!(Capsule::pick(false, Running, false, false, true, true, true, false), Capsule::Added, "a file toast beats the banner");
        assert_eq!(Capsule::pick(false, Running, true, false, false, true, false, false), Capsule::Hover);
    }

    #[test]
    fn a_device_card_outranks_the_hover_capsule_and_the_banner_but_not_an_alarm_or_a_file() {
        use Phase::*;
        // (open, phase, hover, drag, toast, media, track, device)
        assert_eq!(Capsule::pick(false, Idle, false, false, false, false, false, true), Capsule::Device);
        assert_eq!(Capsule::pick(false, Running, true, false, false, true, true, true), Capsule::Device, "the card is an event, hovering is not");
        assert_eq!(Capsule::pick(false, Idle, false, false, false, true, true, true), Capsule::Device, "and the track banner gives way");
        assert_eq!(Capsule::pick(false, Finished, false, false, false, false, false, true), Capsule::TimesUp, "an alarm beats it");
        assert_eq!(Capsule::pick(false, Idle, false, true, false, false, false, true), Capsule::Drop, "a file drag beats it");
        assert_eq!(Capsule::pick(false, Idle, false, false, true, false, false, true), Capsule::Added);
        assert_eq!(Capsule::pick(true, Idle, false, false, false, false, false, true), Capsule::None, "the open panel has no capsule");
    }

    #[test]
    fn the_calendar_dot_gets_its_own_room_only_beside_two_or_more_chips() {
        assert_eq!(dot_slot(true, false, false, true), 0.0);
        assert_eq!(dot_slot(false, false, false, true), 0.0);
        assert_eq!(dot_slot(true, false, true, true), 16.0);
        assert_eq!(dot_slot(true, true, true, true), 16.0);
        assert_eq!(dot_slot(true, true, true, false), 0.0, "no dot, no room");
        // the chips stay centred in what was the pill before, so they fit as they always did
        let w = rest_w(true, true, true) + dot_slot(true, true, true, true);
        assert!(w <= WIN_W);
    }

    #[test]
    fn the_resting_pill_widens_only_when_the_timer_and_media_share_it() {
        assert_eq!(rest_w(false, false, true), COLLAPSED_W);
        assert_eq!(rest_w(true, false, true), COLLAPSED_W, "timer and shelf fit as they always did");
        assert_eq!(rest_w(false, true, true), COLLAPSED_W, "media and shelf fit too");
        assert_eq!(rest_w(true, true, false), REST_TWO_W);
        assert_eq!(rest_w(true, true, true), REST_THREE_W);
        // the widest timer readout ("1:24:58"), the media chip, and the shelf's dot, with the room
        // between them and the capsule's rounded ends (10 each side)
        let (timer, media, dot, gap, ends) = (72.0, media_view::CHIP_W, 8.0, 22.0, 20.0);
        assert!(timer + media + dot + 2.0 * gap + ends <= REST_THREE_W, "three items fit");
        assert!(timer + media + gap + ends <= REST_TWO_W, "two items fit");
        // every hover capsule grows with what it carries and stays inside the window
        for (timer, shelf, media) in [(true, false, false), (true, true, false), (true, false, true), (true, true, true), (false, false, true), (false, true, true)] {
            let w = hover_w(timer, shelf, media);
            assert!(w > COLLAPSED_W && w <= WIN_W, "{timer} {shelf} {media}: {w}");
        }
        assert!(hover_w(true, true, true) > hover_w(true, true, false), "the media buttons add width");
        assert!(hover_w(false, true, true) > hover_w(false, false, true), "the shelf button adds width");
    }

    /// Frames (at 60 Hz) after which the opening pill can hold the notepad, and the frame at which
    /// the spring is formally at rest; the pill's animated size is the same on every frame in
    /// between, so this is exactly what the app sees.
    fn open_timeline() -> (Vec<bool>, usize) {
        let (mut w, mut h) = (Spring::new(COLLAPSED_W), Spring::new(COLLAPSED_H));
        w.set_target(EXPANDED_W);
        h.set_target(EXPANDED_H);
        let mut holds = Vec::new();
        let mut settled_at = None;
        for frame in 1..=120 {
            w.step(1.0 / 60.0);
            h.step(1.0 / 60.0);
            holds.push(pill_holds_notes(w.pos, h.pos));
            if settled_at.is_none() && w.settled() && h.settled() {
                settled_at = Some(frame);
            }
        }
        (holds, settled_at.expect("the opening spring settles within two seconds"))
    }

    #[test]
    fn the_notepad_fits_the_open_pill_but_not_the_closed_one() {
        assert!(pill_holds_notes(EXPANDED_W, EXPANDED_H));
        assert!(!pill_holds_notes(COLLAPSED_W, COLLAPSED_H));
        // tall enough but still narrow, and wide enough but still short
        assert!(!pill_holds_notes(COLLAPSED_W, EXPANDED_H));
        assert!(!pill_holds_notes(EXPANDED_W, COLLAPSED_H));
    }

    #[test]
    fn the_notepad_never_pokes_out_through_a_rounded_corner() {
        // the bottom corners of the window sit close to the pill's rounded bottom corners: a pill
        // that only just reaches below the window must not count while the arc still cuts it off
        let n = notes_rect();
        let h = n.b - TOP + 3.0; // 3 DIP of pill below the window's bottom edge
        assert!(!pill_holds_notes(EXPANDED_W, h), "h={h}");
        assert!(pill_holds_notes(EXPANDED_W, EXPANDED_H));
    }

    #[test]
    fn the_notepad_is_shown_well_before_the_spring_settles_and_stays_shown() {
        let (holds, settled_at) = open_timeline();
        let first = holds.iter().position(|&b| b).expect("the pill opens far enough") + 1;
        // a third of a second of blank panel is what this replaces: it has to be a lot earlier
        assert!(first + 12 <= settled_at, "shown at frame {first}, spring at rest at {settled_at}");
        assert!(first <= 12, "shown at frame {first} (~{} ms)", first * 1000 / 60);
        // once the pill can hold it, the overshoot and settling never take that away again
        assert!(holds[first - 1..].iter().all(|&b| b), "the pill dipped below the notepad again");
    }
}
