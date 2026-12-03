//! Clipboard tab: search field, PINNED / RECENT sections and typed rows, with a "Capture paused"
//! note in the header while capture is off. Image rows carry an eye button: hovering it shows a
//! bigger preview card beside it, clicking it opens the image. Mouse: click to paste, hover for
//! pin and delete. Keyboard: typing searches, arrows move, Enter pastes.

use super::*;
use crate::render::{F, Renderer, color, mix};
use crate::store::{Kind, Sub, ago};

pub const ROW_H: f32 = 52.0;
pub const HDR_H: f32 = 21.0;
/// Distances from a row's right edge where the hover buttons start.
const PIN_ZONE: f32 = 64.0;
const DEL_ZONE: f32 = 38.0;
/// Image rows: the eye button's zone at the right end; pin and delete move left of it.
const EYE_ZONE: f32 = 48.0;
const EYE_R: f32 = 18.0;
/// The preview card: its picture at most this big, its inner padding, and its caption strip.
const CARD_IMG_W: f32 = 218.0;
const CARD_IMG_H: f32 = 200.0;
const CARD_PAD: f32 = 7.0;
const CARD_CAP: f32 = 30.0;

/// Which entries are visible (after search) and where each sits in list space.
#[derive(Default)]
pub struct ListLayout {
    pub headers: Vec<(f32, &'static str)>,
    /// (index into the store's items, top y in list space)
    pub rows: Vec<(usize, f32)>,
    /// Per row: an image (it has the eye button).
    pub image: Vec<bool>,
    pub height: f32,
}

fn matches(it: &ClipItem, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    match it.kind {
        Kind::Image => "image".contains(q),
        Kind::Text => it.preview.to_lowercase().contains(q) || it.sub.label(it.kind).to_lowercase().contains(q),
    }
}

/// Builds the list for the current search text. `items` is already pinned-first.
pub fn build(items: &[ClipItem], query: &str) -> ListLayout {
    let q = query.trim().to_lowercase();
    let mut l = ListLayout::default();
    let mut y = 0.0;
    for (label, want_pinned) in [("PINNED", true), ("RECENT", false)] {
        let mut first = true;
        for (i, it) in items.iter().enumerate() {
            if it.pinned != want_pinned || !matches(it, &q) {
                continue;
            }
            if first {
                l.headers.push((y, label));
                y += HDR_H;
                first = false;
            }
            l.rows.push((i, y));
            l.image.push(it.kind == Kind::Image);
            y += ROW_H;
        }
    }
    l.height = y;
    l
}

pub fn max_scroll(l: &ListLayout) -> f32 {
    (l.height - LIST_VIEW_H).max(0.0)
}

/// Window-space rectangle of a row at list-space `y`.
fn row_rect(y: f32, scroll: f32) -> RectF {
    let p = exp();
    let top = p.t + LIST_TOP + y - scroll;
    RectF { l: p.l + 6.0, t: top, r: p.r - 6.0, b: top + ROW_H - 1.0 }
}

/// Scrolls just enough to bring row `k` into view (an entry that was pinned or unpinned moves to
/// the other section); returns the new scroll offset.
pub fn scroll_to_row(l: &ListLayout, k: usize, scroll: f32) -> f32 {
    let Some(&(_, y)) = l.rows.get(k) else { return scroll };
    let mut s = scroll;
    // include the section header above the first row of a section
    let top = if l.headers.iter().any(|(hy, _)| (hy + HDR_H - y).abs() < 0.01) { y - HDR_H } else { y };
    if top < s {
        s = top;
    } else if y + ROW_H > s + LIST_VIEW_H {
        s = y + ROW_H - LIST_VIEW_H;
    }
    s.clamp(0.0, max_scroll(l))
}

/// Hit-test inside the list. `None` means the point is not over a row.
pub fn hit(x: f32, y: f32, scroll: f32, l: &ListLayout) -> Option<Hit> {
    if !list_viewport().contains(x, y) {
        return None;
    }
    for (k, &(_, ry)) in l.rows.iter().enumerate() {
        let rr = row_rect(ry, scroll);
        if rr.contains(x, y) {
            let image = l.image.get(k).copied().unwrap_or(false);
            if image && x >= rr.r - EYE_ZONE {
                return Some(Hit::RowEye(k));
            }
            let x = if image { x + EYE_ZONE } else { x };
            return Some(if x >= rr.r - DEL_ZONE {
                Hit::RowDel(k)
            } else if x >= rr.r - PIN_ZONE {
                Hit::RowPin(k)
            } else {
                Hit::Row(k)
            });
        }
    }
    None
}

pub fn draw(r: &mut Renderer, v: &View, alpha: f32) {
    let p = exp();
    draw_search(r, v, alpha);

    let vp = list_viewport();
    r.push_clip(vp.d2d());
    if v.list.rows.is_empty() {
        let msg = if v.query.trim().is_empty() {
            "Copy something and it shows up here".to_string()
        } else {
            format!("No matches for \u{201C}{}\u{201D}", v.query.trim())
        };
        r.text(&msg, F::Center, vp.d2d(), color(r.pal.faint, alpha));
    }
    for &(y, label) in &v.list.headers {
        let top = p.t + LIST_TOP + y - v.scroll;
        if top + HDR_H < vp.t || top > vp.b {
            continue;
        }
        let rect = RectF { l: p.l + 19.5, t: top, r: p.l + 220.0, b: top + HDR_H };
        r.text_spaced(label, F::Section, rect.d2d(), color(r.pal.subtle, alpha), 1.0);
    }
    for (k, &(idx, y)) in v.list.rows.iter().enumerate() {
        let rect = row_rect(y, v.scroll);
        if rect.b < vp.t || rect.t > vp.b {
            continue;
        }
        draw_row(r, v, k, idx, rect, alpha);
    }
    r.pop_clip();
    if let Some(k) = v.preview {
        draw_preview(r, v, k, alpha);
    }

    let cy = p.t + FOOTER_CY;
    pill::hline(r, p.t + FOOTER_SEP, alpha);
    // key hints left of the "keep open" pin; when they don't fit (large text) the first ones give way
    let hints = [("\u{2191} \u{2193}", "move"), ("Enter", "paste")];
    let width = |h: &[(&str, &str)]| h.iter().map(|(k, l)| pill::keycap_width(r, k) + 5.0 + r.text_w(F::Hint, l) + 12.0).sum::<f32>();
    let room = btn_pin().l - 4.0 - (p.l + 20.0);
    let first = (0..hints.len()).find(|&i| width(&hints[i..]) <= room).unwrap_or(hints.len());
    let mut x = p.l + 20.0;
    for (key, label) in &hints[first..] {
        x = pill::keycap(r, key, x, cy, alpha) + 5.0;
        let w = r.text_w(F::Hint, label);
        r.text(label, F::Hint, RectF { l: x, t: cy - 9.0, r: x + w + 4.0, b: cy + 9.0 }.d2d(), color(r.pal.muted, alpha));
        x += w + 12.0;
    }
    pill::footer_keys(r, v, cy, alpha);
}

/// Where the preview card for row `k` sits (window space), and the y its arrow points at, or
/// `None` when the row is scrolled out of view or not an image.
fn preview_rect<'a>(v: &View<'a>, k: usize) -> Option<(RectF, f32, &'a ClipItem)> {
    let &(idx, y) = v.list.rows.get(k)?;
    let item = &v.items[idx];
    if item.kind != Kind::Image {
        return None;
    }
    let row = row_rect(y, v.scroll);
    let vp = list_viewport();
    let cy = row.cy();
    if cy < vp.t || cy > vp.b {
        return None;
    }
    // the picture keeps its shape: as wide as allowed, unless that makes it too tall
    let ar = if item.width > 0 && item.height > 0 { item.width as f32 / item.height as f32 } else { 1.5 };
    let (iw, ih) = if CARD_IMG_W / ar <= CARD_IMG_H { (CARD_IMG_W, CARD_IMG_W / ar) } else { (CARD_IMG_H * ar, CARD_IMG_H) };
    let w = iw.max(190.0) + 2.0 * CARD_PAD; // room for the size and "Click to open" under a tall picture
    let h = ih + CARD_PAD + CARD_CAP;
    let right = row.r - 2.0 * EYE_R - 12.0;
    // centred on the row, kept between the search box and the footer
    let top = (cy - h / 2.0).clamp(search_rect().b + 4.0, (exp().t + FOOTER_SEP - 4.0 - h).max(search_rect().b + 4.0));
    Some((RectF { l: right - w, t: top, r: right, b: top + h }, cy, item))
}

fn draw_preview(r: &mut Renderer, v: &View, k: usize, alpha: f32) {
    let Some((card, cy, item)) = preview_rect(v, k) else { return };
    let pal = r.pal;
    let bg = mix(pal.body, pal.wash, 0.07);
    let edge = color(pal.wash, 0.12 * alpha);
    // the arrow towards the eye button, drawn first so the card's edge covers its base
    let (ax, ay) = (card.r + 7.0, cy.clamp(card.t + 16.0, card.b - 16.0));
    r.fill_tri((card.r - 2.0, ay - 8.0), (ax, ay), (card.r - 2.0, ay + 8.0), color(bg, alpha));
    r.line(card.r, ay - 7.5, ax, ay, edge, 1.0);
    r.line(ax, ay, card.r, ay + 7.5, edge, 1.0);
    r.fill_rrect(card.d2d(), 11.0, color(bg, alpha));
    r.stroke_rrect(card.inset(0.5).d2d(), 10.5, edge, 1.0);
    r.fill_rect(RectF { l: card.r - 1.0, t: ay - 7.0, r: card.r + 0.5, b: ay + 7.0 }.d2d(), color(bg, alpha));

    let area = RectF { l: card.l + CARD_PAD, t: card.t + CARD_PAD, r: card.r - CARD_PAD, b: card.b - CARD_CAP };
    let ar = if item.width > 0 && item.height > 0 { item.width as f32 / item.height as f32 } else { 1.5 };
    let iw = area.w().min(area.h() * ar);
    let ih = iw / ar;
    let dest = RectF { l: area.cx() - iw / 2.0, t: area.t, r: area.cx() + iw / 2.0, b: area.t + ih };
    let (px_w, px_h) = (dest.w(), dest.h());
    let bmp = r.preview(item.id, &v.store.image_path(item.id), px_w, px_h).or_else(|| r.thumb(item.id, &v.store.thumb_path(item.id)));
    match bmp {
        Some(b) => r.fill_rrect_cover(&b, dest.d2d(), 7.0, alpha),
        None => {
            r.fill_rrect(dest.d2d(), 7.0, color(pal.tile, alpha));
            r.glyph('\u{E91B}', F::Icon16, dest.cx(), dest.cy(), color(pal.muted, alpha));
        }
    }

    let ccy = card.b - CARD_CAP / 2.0;
    let dims = format!("{} \u{00D7} {}", item.width, item.height);
    r.text(&dims, F::Hint, RectF { l: card.l + CARD_PAD + 3.0, t: ccy - 9.0, r: card.r - 80.0, b: ccy + 9.0 }.d2d(), color(pal.muted, alpha));
    let lw = r.text_w(F::Hint, "Click to open");
    let ll = card.r - CARD_PAD - 3.0 - lw;
    r.text("Click to open", F::Hint, RectF { l: ll, t: ccy - 9.0, r: ll + lw + 4.0, b: ccy + 9.0 }.d2d(), color(pal.subtle, alpha));
}

fn draw_search(r: &Renderer, v: &View, alpha: f32) {
    let pal = r.pal;
    let s = search_rect();
    r.fill_rrect(s.d2d(), s.h() / 2.0, color(pal.field, alpha));
    r.glyph('\u{E721}', F::Icon16, s.l + 22.0, s.cy(), color(pal.muted, alpha));

    let text_l = s.l + 41.0;
    let text_r = if v.paused { draw_paused(r, s, alpha) } else { s.r - 16.0 };
    let text = RectF { l: text_l, t: s.t, r: text_r, b: s.b };
    if v.query.is_empty() {
        r.text("Search clipboard history", F::Title, text.d2d(), color(pal.subtle, alpha));
    } else {
        r.text(v.query, F::Title, text.d2d(), color(pal.text, alpha));
    }
    if v.focused {
        let w = if v.query.is_empty() { 0.0 } else { r.text_w(F::Title, v.query) };
        let x = (text_l + w + 1.0).min(text.r);
        r.line(x, s.cy() - 8.5, x, s.cy() + 8.5, color(pal.text, alpha * 0.9), 1.2);
    }
}

fn draw_row(r: &mut Renderer, v: &View, k: usize, idx: usize, rect: RectF, alpha: f32) {
    let item = &v.items[idx];
    let selected = v.sel == Some(k);
    let hovered = matches!(v.hover, Hit::Row(j) | Hit::RowPin(j) | Hit::RowDel(j) | Hit::RowEye(j) if j == k);
    let image = item.kind == Kind::Image;
    // image rows keep the eye button at the right end; pin and delete sit left of it
    let shift = if image { EYE_ZONE } else { 0.0 };
    let cy = rect.cy();
    let pal = r.pal;

    if selected {
        r.fill_rrect(rect.d2d(), 12.0, color(pal.sel_fill(), alpha));
        r.stroke_rrect(rect.inset(0.6).d2d(), 11.4, color(pal.sel_edge(), alpha), 1.2);
    }

    // ---- leading icon / thumbnail ----
    let text_l;
    match item.kind {
        Kind::Image => {
            let bx = RectF { l: rect.l + 10.0, t: cy - 20.0, r: rect.l + 64.0, b: cy + 20.0 };
            match r.thumb(item.id, &v.store.thumb_path(item.id)) {
                Some(bmp) => r.fill_rrect_cover(&bmp, bx.d2d(), 6.0, alpha),
                None => {
                    r.fill_rrect(bx.d2d(), 6.0, color(pal.tile, alpha));
                    r.glyph('\u{E91B}', F::Icon16, bx.cx(), bx.cy(), color(pal.muted, alpha));
                }
            }
            text_l = bx.r + 10.3;
        }
        Kind::Text => {
            let c = color(if selected { pal.clip } else { pal.muted }, alpha);
            let cx = rect.l + 18.6;
            match item.sub {
                Sub::Plain => r.glyph('\u{E8E4}', F::Icon14, cx, cy, c),
                Sub::Link => r.glyph('\u{E71B}', F::Icon14, cx, cy, c),
                Sub::Code => {
                    // "< >" brackets (the icon font's code glyph is "{ }")
                    let k = 4.6;
                    r.line(cx - 2.2, cy - k, cx - 6.4, cy, c, 1.4);
                    r.line(cx - 6.4, cy, cx - 2.2, cy + k, c, 1.4);
                    r.line(cx + 2.2, cy - k, cx + 6.4, cy, c, 1.4);
                    r.line(cx + 6.4, cy, cx + 2.2, cy + k, c, 1.4);
                }
            }
            text_l = rect.l + 37.7;
        }
    }

    // ---- title + subtitle ----
    let right_limit = rect.r
        - shift
        - if hovered {
            PIN_ZONE + 4.0
        } else if item.pinned {
            34.0
        } else {
            14.0
        };
    let (title, font) = match item.kind {
        Kind::Image => ("Image", F::Row),
        Kind::Text => (item.preview.as_str(), if item.sub == Sub::Code { F::RowMono } else { F::Row }),
    };
    // each line gets a box as tall as its text, so the "text size" setting does not clip it
    let line_h = 16.0 * r.text_scale;
    let title_r = RectF { l: text_l, t: cy + 0.5 - line_h, r: right_limit.max(text_l + 10.0), b: cy + 0.5 };
    r.text(title, font, title_r.d2d(), color(pal.text, alpha));

    let label = match item.kind {
        Kind::Image => format!("{} \u{00D7} {}", item.width, item.height),
        Kind::Text => item.sub.label(item.kind).to_string(),
    };
    let subtitle = if item.pinned { label } else { format!("{label} \u{00B7} {}", ago(v.now, item.ts)) };
    let sub_r = RectF { l: text_l, t: cy - 0.5, r: title_r.r, b: cy - 0.5 + line_h };
    r.text(&subtitle, F::RowSub, sub_r.d2d(), color(pal.subtle, alpha));

    // ---- trailing controls ----
    if image {
        let on = v.hover == Hit::RowEye(k);
        let ex = rect.r - EYE_ZONE / 2.0 - 1.0;
        r.fill_circle(ex, cy, EYE_R, color(pal.wash, if on { 0.14 } else { 0.07 } * alpha));
        // an eye outline: two lids (arcs of one circle size) and a pupil; the icon font's eye has no lower lid
        let ec = color(if on { pal.text } else { pal.text2 }, alpha);
        let (half, sag) = (7.5f32, 4.5f32);
        let rad = (half * half + sag * sag) / (2.0 * sag);
        let span = (half / rad).asin().to_degrees();
        r.arc_from(ex, cy + rad - sag, rad, 1.4, ec, -span, 2.0 * span);
        r.arc_from(ex, cy - rad + sag, rad, 1.4, ec, 180.0 - span, 2.0 * span);
        r.ring(ex, cy, 2.6, 1.4, ec);
    }
    let rx = rect.r - shift;
    if hovered {
        let pin_hover = v.hover == Hit::RowPin(k);
        let pin_c = if item.pinned { pal.pin } else if pin_hover { pal.text } else { pal.subtle };
        r.pin(rx - 51.0, cy, 14.0, color(pin_c, alpha), item.pinned);
        let del_c = if v.hover == Hit::RowDel(k) { pal.danger } else { pal.subtle };
        r.glyph('\u{E711}', F::Icon12, rx - 21.0, cy, color(del_c, alpha));
    } else if item.pinned {
        r.pin(rx - 18.0, cy, 14.0, color(pal.pin, alpha), true);
    }
}

/// "Capture paused" at the right end of the search box (the header has no room left for it now
/// that it holds three tabs). Amber, like the pin: that colour means "held" here. Returns the
/// left edge of the label, so the typed text can stop short of it.
fn draw_paused(r: &Renderer, field: RectF, alpha: f32) -> f32 {
    let label = "Capture paused";
    let w = r.text_w(F::Hint, label);
    let right = field.r - 16.0;
    r.text(
        label,
        F::Hint,
        RectF { l: right - w - 4.0, t: field.t, r: right, b: field.b }.d2d(),
        color(r.pal.pin, alpha),
    );
    right - w - 12.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ClipItem;

    fn item(id: u64, text: &str, pinned: bool) -> ClipItem {
        ClipItem {
            id,
            kind: Kind::Text,
            sub: crate::store::classify(text),
            hash: id,
            preview: text.to_string(),
            chars: text.len() as u32,
            width: 0,
            height: 0,
            bytes: 0,
            pinned,
            ts: 0,
        }
    }

    fn image(id: u64) -> ClipItem {
        ClipItem { kind: Kind::Image, preview: String::new(), width: 10, height: 10, ..item(id, "", false) }
    }

    #[test]
    fn sections_group_pinned_first_with_headers() {
        let items = vec![item(1, "pinned one", true), item(2, "recent a", false), item(3, "recent b", false)];
        let l = build(&items, "");
        assert_eq!(l.headers.iter().map(|h| h.1).collect::<Vec<_>>(), vec!["PINNED", "RECENT"]);
        assert_eq!(l.rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![0, 1, 2]);
        // header, row, header, row, row
        assert_eq!(l.headers[0].0, 0.0);
        assert_eq!(l.rows[0].1, HDR_H);
        assert_eq!(l.headers[1].0, HDR_H + ROW_H);
        assert_eq!(l.rows[1].1, HDR_H + ROW_H + HDR_H);
        assert_eq!(l.height, 2.0 * HDR_H + 3.0 * ROW_H);
    }

    #[test]
    fn no_pinned_means_no_pinned_header() {
        let l = build(&[item(1, "a", false)], "");
        assert_eq!(l.headers.len(), 1);
        assert_eq!(l.headers[0].1, "RECENT");
    }

    #[test]
    fn search_filters_case_insensitively_and_matches_kinds() {
        let items = vec![
            item(1, "Meeting moved to 4 pm", false),
            item(2, "https://example.com/release-notes", false),
            item(3, "SELECT id FROM orders;", false),
            image(4),
        ];
        assert_eq!(build(&items, "MEETING").rows.len(), 1);
        assert_eq!(build(&items, "release").rows[0].0, 1);
        assert_eq!(build(&items, "link").rows[0].0, 1); // matches the type label too
        assert_eq!(build(&items, "code").rows[0].0, 2);
        assert_eq!(build(&items, "imag").rows[0].0, 3);
        assert_eq!(build(&items, "  ").rows.len(), 4); // blank query = everything
        let none = build(&items, "zzz");
        assert!(none.rows.is_empty() && none.headers.is_empty() && none.height == 0.0);
    }

    #[test]
    fn scroll_bounds_and_follow_selection() {
        let items: Vec<ClipItem> = (0..30).map(|i| item(i, &format!("row {i}"), false)).collect();
        let l = build(&items, "");
        assert!(max_scroll(&l) > 0.0);
        assert_eq!(max_scroll(&build(&items[..3], "")), 0.0);
        // first row: scroll back to the very top (header visible)
        assert_eq!(scroll_to_row(&l, 0, 200.0), 0.0);
        // moving far down scrolls just enough to reveal the row
        let s = scroll_to_row(&l, 25, 0.0);
        let (_, y) = l.rows[25];
        assert!(y + ROW_H <= s + LIST_VIEW_H + 0.01 && y >= s);
        // already visible rows do not move the list
        assert_eq!(scroll_to_row(&l, 1, 0.0), 0.0);
    }

    #[test]
    fn hit_zones_split_row_into_body_pin_and_delete() {
        let l = build(&[item(1, "a", false)], "");
        let (_, y) = l.rows[0];
        let rr = row_rect(y, 0.0);
        let cy = rr.cy();
        assert_eq!(hit(rr.l + 30.0, cy, 0.0, &l), Some(Hit::Row(0)));
        assert_eq!(hit(rr.r - 50.0, cy, 0.0, &l), Some(Hit::RowPin(0)));
        assert_eq!(hit(rr.r - 10.0, cy, 0.0, &l), Some(Hit::RowDel(0)));
        assert_eq!(hit(rr.l + 30.0, rr.b + 40.0, 0.0, &l), None);
    }

    #[test]
    fn image_rows_put_the_eye_last_and_shift_pin_and_delete() {
        let l = build(&[image(1)], "");
        let rr = row_rect(l.rows[0].1, 0.0);
        let cy = rr.cy();
        assert_eq!(hit(rr.r - 10.0, cy, 0.0, &l), Some(Hit::RowEye(0)));
        assert_eq!(hit(rr.r - EYE_ZONE - 10.0, cy, 0.0, &l), Some(Hit::RowDel(0)));
        assert_eq!(hit(rr.r - EYE_ZONE - 50.0, cy, 0.0, &l), Some(Hit::RowPin(0)));
        assert_eq!(hit(rr.l + 30.0, cy, 0.0, &l), Some(Hit::Row(0)));
    }
}
