//! When the collapsed pill tells you an event is about to start: a lime dot from the chosen
//! "heads-up" time until the event begins, a short peek at that moment, and a second one when the
//! event starts. This is only the timing, from the events and the clock; `app.rs` shows the result.
//!
//! No polling: `Plan::wake` is the next moment anything here changes, and the app sets one timer
//! for it.

use crate::gcal::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// "Standup in 10 min".
    Soon,
    /// "Standup starting now".
    Now,
}

/// How long each peek stays up, in seconds.
pub const SOON_SHOW: i64 = 5;
pub const NOW_SHOW: i64 = 30;
/// A peek whose moment has come waits this long for a free pill, then is skipped.
pub const GRACE: i64 = 30;

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// The event the dot is for (the earliest one inside its heads-up window).
    pub dot: Option<usize>,
    /// The peek that should be on the pill now, if it has not been shown yet.
    pub due: Option<(Kind, usize)>,
    /// The next moment (Unix seconds) at which this plan can change.
    pub wake: Option<i64>,
}

/// A peek already shown or dismissed: the event's start and title (two invitations at the same
/// time are two events), and which peek.
pub type Done = (i64, String, Kind);

/// What the pill should say at `now`. `heads_min` is the setting (0 = off); `done` lists the peeks
/// already shown or dismissed. All-day and finished events are ignored.
pub fn plan(events: &[Event], now: i64, heads_min: u32, done: &[Done]) -> Plan {
    if heads_min == 0 {
        return Plan::default();
    }
    let head = heads_min as i64 * 60;
    let mut p = Plan::default();
    let mut dot_start = i64::MAX;
    let mut due: Option<(i64, i64, Kind, usize)> = None; // (when it was due, event start, kind, event)
    for (i, e) in events.iter().enumerate().filter(|(_, e)| !e.all_day && e.end > now) {
        let s = e.start;
        if s - head <= now && now < s && s < dot_start {
            dot_start = s;
            p.dot = Some(i);
        }
        for (kind, at) in [(Kind::Soon, s - head), (Kind::Now, s)] {
            let live = now >= at && now < at + GRACE && (kind == Kind::Now || now < s);
            if live && !done.iter().any(|(st, t, k)| *st == s && *t == e.title && *k == kind) && due.is_none_or(|(a, st, ..)| (at, s) < (a, st)) {
                due = Some((at, s, kind, i));
            }
        }
        for edge in [s - head, s, s - head + GRACE, s + GRACE] {
            if edge > now && p.wake.is_none_or(|w| edge < w) {
                p.wake = Some(edge);
            }
        }
    }
    p.due = due.map(|(_, _, k, i)| (k, i));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(start: i64, mins: i64) -> Event {
        Event { title: "E".into(), start, end: start + mins * 60, all_day: false, place: String::new(), join: None }
    }

    const S: i64 = 1_000_000;

    fn d(start: i64, kind: Kind) -> Done {
        (start, "E".into(), kind)
    }

    #[test]
    fn nothing_shows_until_the_heads_up_time_and_the_wake_up_is_that_moment() {
        let p = plan(&[ev(S, 30)], S - 3600, 10, &[]);
        assert_eq!((p.dot, p.due, p.wake), (None, None, Some(S - 600)));
    }

    #[test]
    fn at_the_heads_up_time_there_is_a_dot_and_a_peek_that_is_asked_for_only_once() {
        let at = S - 600;
        let p = plan(&[ev(S, 30)], at, 10, &[]);
        assert_eq!((p.dot, p.due), (Some(0), Some((Kind::Soon, 0))));
        assert_eq!(p.wake, Some(at + GRACE), "the next change is the end of the peek's grace");
        let shown = plan(&[ev(S, 30)], at + 2, 10, &[d(S, Kind::Soon)]);
        assert_eq!((shown.dot, shown.due), (Some(0), None), "the dot stays, the peek is not asked for again");
        assert_eq!(shown.wake, Some(at + GRACE));
    }

    #[test]
    fn a_peek_that_found_no_free_pill_within_the_grace_is_skipped_but_the_dot_stays() {
        let p = plan(&[ev(S, 30)], S - 600 + GRACE, 10, &[]);
        assert_eq!((p.dot, p.due), (Some(0), None));
        assert_eq!(p.wake, Some(S), "next: the event starts");
    }

    #[test]
    fn when_the_event_starts_the_dot_goes_and_a_starting_now_peek_is_due() {
        let p = plan(&[ev(S, 30)], S, 10, &[d(S, Kind::Soon)]);
        assert_eq!((p.dot, p.due), (None, Some((Kind::Now, 0))));
        assert_eq!(p.wake, Some(S + GRACE));
        assert_eq!(plan(&[ev(S, 30)], S + GRACE, 10, &[d(S, Kind::Soon)]).due, None, "late for it");
        let p = plan(&[ev(S, 30)], S + GRACE, 10, &[]);
        assert_eq!((p.dot, p.due, p.wake), (None, None, None), "nothing left to say about this event");
    }

    #[test]
    fn a_soon_peek_never_shows_once_the_event_has_begun() {
        // heads-up of 5 min but the pill only got free after the start: the Now peek is the one
        let p = plan(&[ev(S, 30)], S + 1, 5, &[]);
        assert_eq!(p.due, Some((Kind::Now, 0)));
    }

    #[test]
    fn off_says_nothing_at_all() {
        assert_eq!(plan(&[ev(S, 30)], S - 100, 0, &[]), Plan::default());
    }

    #[test]
    fn all_day_and_finished_events_are_ignored() {
        let mut all_day = ev(S, 30);
        all_day.all_day = true;
        assert_eq!(plan(&[all_day], S - 100, 10, &[]), Plan::default());
        assert_eq!(plan(&[ev(S - 7200, 30)], S - 100, 10, &[]), Plan::default());
    }

    #[test]
    fn overlapping_events_show_the_earlier_one_first_and_the_other_once_it_is_done() {
        let events = [ev(S, 60), ev(S + 10, 60)];
        // 10 minutes before the first: only it is inside its window
        let p = plan(&events, S - 600, 10, &[]);
        assert_eq!((p.dot, p.due), (Some(0), Some((Kind::Soon, 0))));
        // 10 seconds later both are inside theirs: the earlier is still the dot and the first peek
        let p = plan(&events, S - 590, 10, &[]);
        assert_eq!((p.dot, p.due), (Some(0), Some((Kind::Soon, 0))));
        let p = plan(&events, S - 590, 10, &[d(S, Kind::Soon)]);
        assert_eq!((p.dot, p.due), (Some(0), Some((Kind::Soon, 1))), "then the later one's own peek");
    }

    #[test]
    fn the_wake_up_is_always_in_the_future_and_the_soonest_of_all_events() {
        let events = [ev(S + 5000, 30), ev(S, 30)];
        for now in [S - 5000, S - 601, S - 600, S - 1, S, S + 29, S + 31, S + 4000, S + 9000] {
            if let Some(w) = plan(&events, now, 10, &[]).wake {
                assert!(w > now, "wake {w} is not after {now}");
            }
        }
        assert_eq!(plan(&events, S - 5000, 10, &[]).wake, Some(S - 600));
    }

    #[test]
    fn two_events_at_the_same_time_each_get_their_own_peek() {
        let mut other = ev(S, 60);
        other.title = "Other".into();
        let events = [ev(S, 60), other];
        let p = plan(&events, S - 600, 10, &[]);
        assert_eq!(p.due, Some((Kind::Soon, 0)));
        let p = plan(&events, S - 599, 10, &[d(S, Kind::Soon)]);
        assert_eq!(p.due, Some((Kind::Soon, 1)), "the first one's peek does not use up the second's");
        let both = [d(S, Kind::Soon), (S, "Other".into(), Kind::Soon)];
        assert_eq!(plan(&events, S - 598, 10, &both).due, None);
    }
}
