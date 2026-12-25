//! Non-destructive editing. A take is a list of clips that point into the
//! original recordings, so no edit ever changes recorded audio.

use serde::{Deserialize, Serialize};

/// All positions and lengths are samples at 48 kHz.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    /// File name inside the project's `audio` folder.
    pub file: String,
    /// First sample used from the file.
    pub offset: i64,
    /// Position on the timeline.
    pub start: i64,
    pub len: i64,
    #[serde(default)]
    pub fade_in: i64,
    #[serde(default)]
    pub fade_out: i64,
    /// Volume of this block in dB, before the effects.
    #[serde(default)]
    pub gain: f32,
}

impl Clip {
    pub fn end(&self) -> i64 {
        self.start + self.len
    }

    /// True when `next` simply carries on this clip, as after a split.
    pub fn continues_into(&self, next: &Clip) -> bool {
        self.file == next.file
            && self.end() == next.start
            && self.offset + self.len == next.offset
            && self.fade_out == 0
            && next.fade_in == 0
            && self.gain == next.gain
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fade {
    In,
    Out,
}

pub fn end(clips: &[Clip]) -> i64 {
    clips.last().map_or(0, Clip::end)
}

pub fn split(clips: &mut Vec<Clip>, at: i64) -> bool {
    let Some(i) = clips.iter().position(|c| c.start < at && at < c.end()) else {
        return false;
    };
    let mut right = clips[i].clone();
    let left = &mut clips[i];
    let cut = at - left.start;
    right.start = at;
    right.offset += cut;
    right.len -= cut;
    right.fade_in = 0;
    right.fade_out = right.fade_out.min(right.len);
    left.len = cut;
    left.fade_out = 0;
    left.fade_in = left.fade_in.min(cut);
    clips.insert(i + 1, right);
    true
}

/// Removes everything between `from` and `to` and leaves a gap.
pub fn clear(clips: &mut Vec<Clip>, from: i64, to: i64) {
    if to <= from {
        return;
    }
    split(clips, from);
    split(clips, to);
    clips.retain(|c| c.end() <= from || c.start >= to);
}

/// Deletes a range. With `ripple`, later clips move up to close the gap.
pub fn delete(clips: &mut Vec<Clip>, from: i64, to: i64, ripple: bool) {
    clear(clips, from, to);
    if ripple {
        for c in clips.iter_mut().filter(|c| c.start >= to) {
            c.start -= to - from;
        }
    }
}

/// Keeps only the range. With `ripple`, it moves to the start of the take.
pub fn trim(clips: &mut Vec<Clip>, from: i64, to: i64, ripple: bool) {
    clear(clips, to, i64::MAX);
    delete(clips, 0, from, ripple);
}

/// Fades in from `from`, or out to `to`, over the length of the range.
pub fn fade(clips: &mut Vec<Clip>, kind: Fade, from: i64, to: i64) {
    match kind {
        Fade::In => {
            split(clips, from);
            if let Some(c) = clips.iter_mut().find(|c| c.end() > from && c.start < to) {
                c.fade_in = (to - c.start).min(c.len - c.fade_out);
            }
        }
        Fade::Out => {
            split(clips, to);
            if let Some(c) = clips.iter_mut().rev().find(|c| c.start < to && c.end() > from) {
                c.fade_out = (c.end() - from).min(c.len - c.fade_in);
            }
        }
    }
}

/// Places a new recording, replacing whatever was there.
pub fn place(clips: &mut Vec<Clip>, clip: Clip) {
    if clip.len <= 0 {
        return;
    }
    clear(clips, clip.start, clip.end());
    let i = clips.partition_point(|c| c.start < clip.start);
    clips.insert(i, clip);
}

/// The shortest block that trimming leaves.
const SHORTEST: i64 = 2_400;

/// Moves a block so that it becomes number `to`, near `start`. No other block
/// is ever covered. With `ripple` the hole closes and the others make room.
pub fn move_clip(clips: &mut Vec<Clip>, i: usize, to: usize, start: i64, ripple: bool) {
    if i >= clips.len() || (ripple && i == to) {
        return;
    }
    let mut c = clips.remove(i);
    let to = to.min(clips.len());
    if ripple {
        for later in &mut clips[i..] {
            later.start -= c.len;
        }
        c.start = to.checked_sub(1).map_or(0, |j| clips[j].end());
        for later in &mut clips[to..] {
            later.start += c.len;
        }
    } else {
        c.start = to.checked_sub(1).map_or(0, |j| clips[j].end()).max(start);
        let mut free = c.end();
        for later in &mut clips[to..] {
            later.start = later.start.max(free);
            free = later.end();
        }
    }
    clips.insert(to, c);
}

/// Drags the edges of a block to `from` and `to`. Audio that was trimmed away
/// comes back when an edge is dragged out again, as far as the recording goes.
pub fn resize_clip(clips: &mut [Clip], i: usize, from: i64, to: i64, recorded: i64, ripple: bool) {
    let Some(old) = clips.get(i).cloned() else { return };
    let (mut low, mut high) = (old.start - old.offset, old.start - old.offset + recorded);
    if !ripple {
        low = low.max(i.checked_sub(1).map_or(0, |j| clips[j].end()));
        high = high.min(clips.get(i + 1).map_or(i64::MAX, |n| n.start));
    }
    if high - low < SHORTEST {
        return;
    }
    let from = from.clamp(low, high - SHORTEST);
    let to = to.clamp(from + SHORTEST, high);
    let c = &mut clips[i];
    c.offset += from - old.start;
    c.len = to - from;
    c.start = if ripple { old.start } else { from };
    c.fade_in = c.fade_in.min(c.len);
    c.fade_out = c.fade_out.min(c.len - c.fade_in);
    if ripple {
        for later in &mut clips[i + 1..] {
            later.start += to - from - old.len;
        }
    }
}

/// Puts a copy right behind the block. Later blocks move up.
pub fn duplicate(clips: &mut Vec<Clip>, i: usize) {
    let Some(mut copy) = clips.get(i).cloned() else { return };
    copy.start = copy.end();
    for later in &mut clips[i + 1..] {
        later.start += copy.len;
    }
    clips.insert(i + 1, copy);
}

pub fn close_gaps(clips: &mut [Clip]) {
    let mut at = 0;
    for c in clips {
        c.start = at;
        at = c.end();
    }
}

/// Finds long silences in a recording, given its loudest value per `block`
/// samples. A short rest stays on both sides, so speech still sounds natural.
pub fn pauses(peaks: &[f32], block: i64) -> Vec<(i64, i64)> {
    const WINDOW: usize = 10; // about 50 ms
    const LONG: i64 = 38_400; // 0.8 s
    const REST: i64 = 9_600; // 0.2 s
    let levels: Vec<f32> = peaks.chunks(WINDOW).map(|w| w.iter().fold(0.0, |a: f32, &b| a.max(b))).collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let Some(last) = sorted.len().checked_sub(1) else { return vec![] };
    let (room, speech) = (sorted[last / 10], sorted[last * 9 / 10]);
    if speech <= room * 4.0 {
        return vec![]; // no clear difference between speech and silence
    }
    let limit = (room * 3.0).clamp(speech * 0.02, speech * 0.15);
    let step = WINDOW as i64 * block;
    let mut found = vec![];
    let mut from = 0;
    for i in 0..=levels.len() {
        if levels.get(i).is_some_and(|&l| l < limit) {
            continue;
        }
        let (a, b) = (from as i64 * step, i as i64 * step);
        if b - a >= LONG {
            found.push((a + REST, b - REST));
        }
        from = i + 1;
    }
    found
}

/// A piece of the video that is kept. The pieces play one after another, so
/// the video file itself is never changed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// Position in the video file.
    pub src: i64,
    pub len: i64,
}

pub fn parts_len(parts: &[Part]) -> i64 {
    parts.iter().map(|p| p.len).sum()
}

pub fn split_parts(parts: &mut Vec<Part>, at: i64) {
    let mut start = 0;
    for i in 0..parts.len() {
        let p = parts[i];
        if at > start && at < start + p.len {
            let left = at - start;
            parts[i].len = left;
            parts.insert(i + 1, Part { src: p.src + left, len: p.len - left });
            return;
        }
        start += p.len;
    }
}

/// Takes a range of the timeline out of the video. What follows moves up.
pub fn cut_parts(parts: &mut Vec<Part>, from: i64, to: i64) {
    if to <= from {
        return;
    }
    split_parts(parts, from);
    split_parts(parts, to);
    let mut start = 0;
    parts.retain(|p| {
        let inside = start >= from && start + p.len <= to;
        start += p.len;
        !inside
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: i64, len: i64) -> Clip {
        Clip { file: "a.wav".into(), offset: 1000, start, len, fade_in: 0, fade_out: 0, gain: 0.0 }
    }

    fn spans(c: &[Clip]) -> Vec<(i64, i64, i64)> {
        c.iter().map(|c| (c.start, c.end(), c.offset)).collect()
    }

    #[test]
    fn split_keeps_audio_in_place() {
        let mut c = vec![clip(100, 50)];
        assert!(split(&mut c, 120));
        assert_eq!(spans(&c), [(100, 120, 1000), (120, 150, 1020)]);
        assert!(c[0].continues_into(&c[1]));
        assert!(!split(&mut c, 120), "an edge is not split again");
        assert!(!split(&mut c, 500));
    }

    #[test]
    fn delete_with_and_without_ripple() {
        let mut c = vec![clip(0, 100), clip(100, 100)];
        delete(&mut c, 50, 150, false);
        assert_eq!(spans(&c), [(0, 50, 1000), (150, 200, 1050)]);
        let mut c = vec![clip(0, 100), clip(100, 100)];
        delete(&mut c, 50, 150, true);
        assert_eq!(spans(&c), [(0, 50, 1000), (50, 100, 1050)]);
    }

    #[test]
    fn trim_keeps_the_selection() {
        let mut c = vec![clip(0, 100), clip(100, 100)];
        trim(&mut c, 30, 120, true);
        assert_eq!(spans(&c), [(0, 70, 1030), (70, 90, 1000)]);
        let mut c = vec![clip(0, 100)];
        trim(&mut c, 30, 60, false);
        assert_eq!(spans(&c), [(30, 60, 1030)]);
    }

    #[test]
    fn punch_in_replaces_only_its_range() {
        let mut c = vec![clip(0, 100)];
        let mut new = clip(40, 20);
        new.file = "b.wav".into();
        place(&mut c, new);
        assert_eq!(spans(&c), [(0, 40, 1000), (40, 60, 1000), (60, 100, 1060)]);
        assert_eq!(c[1].file, "b.wav");
    }

    #[test]
    fn fades_fit_their_clip() {
        let mut c = vec![clip(0, 100)];
        fade(&mut c, Fade::In, 0, 30);
        fade(&mut c, Fade::Out, 10, 100);
        assert_eq!((c[0].fade_in, c[0].fade_out), (30, 70));
        split(&mut c, 20);
        assert_eq!((c[0].fade_in, c[0].fade_out), (20, 0));
        assert_eq!((c[1].fade_in, c[1].fade_out), (0, 70));
    }

    #[test]
    fn moving_blocks_never_covers_another() {
        let blocks = || vec![clip(0, 100), clip(100, 50), clip(150, 30)];
        let mut c = blocks();
        move_clip(&mut c, 0, 2, 0, true);
        assert_eq!(spans(&c).iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), [(0, 50), (50, 80), (80, 180)]);
        let mut c = blocks();
        move_clip(&mut c, 2, 0, 0, true);
        assert_eq!(c.iter().map(|x| (x.start, x.len)).collect::<Vec<_>>(), [(0, 30), (30, 100), (130, 50)]);
        let mut c = blocks();
        move_clip(&mut c, 0, 0, 20, false);
        assert_eq!(c.iter().map(|x| x.start).collect::<Vec<_>>(), [20, 120, 170]);
        let mut c = blocks();
        move_clip(&mut c, 1, 2, 400, false);
        assert_eq!(c.iter().map(|x| (x.start, x.len)).collect::<Vec<_>>(), [(0, 100), (150, 30), (400, 50)]);
    }

    #[test]
    fn dragging_an_edge_trims_and_restores() {
        let mut c = vec![clip(0, 10_000), clip(10_000, 5_000)];
        resize_clip(&mut c, 0, 2_000, 10_000, 20_000, true);
        assert_eq!(spans(&c), [(0, 8_000, 3_000), (8_000, 13_000, 1_000)]);
        resize_clip(&mut c, 0, -99_999, 8_000, 20_000, true);
        assert_eq!(spans(&c)[0], (0, 11_000, 0), "not beyond the start of the recording");
        let mut c = vec![clip(0, 10_000), clip(10_000, 5_000)];
        resize_clip(&mut c, 0, 0, 12_000, 20_000, false);
        assert_eq!(c[0].end(), 10_000, "not into the next block");
        resize_clip(&mut c, 0, 0, 5, 20_000, false);
        assert_eq!(c[0].len, SHORTEST);
        assert_eq!(c[1].start, 10_000);
    }

    #[test]
    fn duplicates_and_closes_gaps() {
        let mut c = vec![clip(10, 100), clip(200, 50)];
        duplicate(&mut c, 0);
        assert_eq!(c.iter().map(|x| x.start).collect::<Vec<_>>(), [10, 110, 300]);
        close_gaps(&mut c);
        assert_eq!(c.iter().map(|x| x.start).collect::<Vec<_>>(), [0, 100, 200]);
    }

    #[test]
    fn finds_long_pauses_only() {
        let block = 256;
        let seconds = |s: f64| (s * 48_000.0 / block as f64) as usize;
        let mut p = vec![0.3; seconds(2.0)];
        p.extend(vec![0.002; seconds(2.0)]);
        p.extend(vec![0.3; seconds(2.0)]);
        p.extend(vec![0.002; seconds(0.4)]);
        p.extend(vec![0.3; seconds(2.0)]);
        let found = pauses(&p, block);
        assert_eq!(found.len(), 1);
        let (a, b) = found[0];
        assert!((a - 105_600).abs() < 5_000 && (b - 182_400).abs() < 5_000, "{found:?}");
        assert!(pauses(&vec![0.3; 1000], block).is_empty());
        assert!(pauses(&[], block).is_empty());
    }

    #[test]
    fn cuts_the_video() {
        let mut p = vec![Part { src: 0, len: 1000 }];
        cut_parts(&mut p, 200, 300);
        assert_eq!(p, [Part { src: 0, len: 200 }, Part { src: 300, len: 700 }]);
        // 150..250 on the new timeline is 150..200 and 300..350 of the file.
        cut_parts(&mut p, 150, 250);
        assert_eq!(p, [Part { src: 0, len: 150 }, Part { src: 350, len: 650 }]);
        split_parts(&mut p, 150); // already a border
        assert_eq!(p.len(), 2);
        cut_parts(&mut p, 0, 150);
        assert_eq!(p, [Part { src: 350, len: 650 }]);
        assert_eq!(parts_len(&p), 650);
    }
}
