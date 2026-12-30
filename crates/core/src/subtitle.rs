//! The subtitle line of the timeline: sorted cues that never overlap, and one look for all of them, of which a cue
//! may change a part.
mod web;

use crate::{Project, SECOND, Time, within};
use serde::{Deserialize, Serialize};

/// No cue starts or lasts beyond this; edits and the file check agree on it.
pub(crate) const CUE_LIMIT: Time = Time::MAX / 16;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub start: Time,
    pub duration: Time,
    pub text: String,
    /// When each word of `text` begins, from the start of the cue, as speech recognition heard it. Empty for
    /// typed and edited cues. A translation added under what was said has none, so there may be fewer than words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Time>,
    #[serde(default, skip_serializing_if = "crate::usual")]
    pub style: CueStyle,
}

/// What one cue has different from the style of all subtitles, see [`SubtitleStyle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CueStyle {
    pub size: Option<f32>,
    pub color: Option<[u8; 3]>,
    pub bottom: Option<f32>,
}

impl Cue {
    pub fn end(&self) -> Time {
        self.start + self.duration
    }

    /// How the cue looks where the subtitles have the style `all`.
    pub fn styled(&self, all: &SubtitleStyle) -> SubtitleStyle {
        let CueStyle { size, color, bottom } = self.style;
        SubtitleStyle {
            size: size.unwrap_or(all.size),
            color: color.unwrap_or(all.color),
            bottom: bottom.unwrap_or(all.bottom),
            ..all.clone()
        }
    }

    /// Which word (counting from 0) is being said `t` after the cue began: as heard, or else guessed from
    /// each word's share of the letters.
    pub fn word_at(&self, t: Time) -> usize {
        let weights: Vec<usize> = self.text.split_whitespace().map(|w| w.chars().count()).collect();
        if !self.words.is_empty() && self.words.len() <= weights.len() {
            return self.words.partition_point(|&w| w <= t).saturating_sub(1);
        }
        let total: usize = weights.iter().sum();
        if total == 0 || self.duration <= 0 {
            return 0;
        }
        let reached = (t.clamp(0, self.duration - 1) as i128 * total as i128 / self.duration as i128) as usize;
        let mut used = 0;
        weights
            .iter()
            .position(|w| {
                used += w;
                reached < used
            })
            .unwrap_or(weights.len() - 1)
    }
}

/// Lengths are fractions, so the look is the same at every output size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    /// A font file. Empty uses the system's Korean font.
    pub font: String,
    /// Line height as a fraction of the picture height.
    pub size: f32,
    pub color: [u8; 3],
    pub outline_color: [u8; 3],
    /// Outline width as a fraction of the line height.
    pub outline: f32,
    /// Shadow offset as a fraction of the line height.
    pub shadow: f32,
    /// Opacity of the box behind the text, 0 for none.
    pub background: f32,
    /// Where the bottom of the text sits, from the top of the picture.
    pub bottom: f32,
    /// The colour of the word being said, in subtitles that follow the speech word by word.
    pub highlight: Option<[u8; 3]>,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: String::new(),
            size: 0.065,
            color: [255, 255, 255],
            outline_color: [0, 0, 0],
            outline: 0.07,
            shadow: 0.0,
            background: 0.0,
            bottom: 0.93,
            highlight: None,
        }
    }
}

impl SubtitleStyle {
    pub fn presets() -> [(&'static str, Self); 4] {
        let base = Self::default();
        [
            ("외곽선", base.clone()),
            (
                "노란 글자",
                Self {
                    color: [255, 225, 60],
                    ..base.clone()
                },
            ),
            (
                "검은 상자",
                Self {
                    outline: 0.0,
                    background: 0.65,
                    ..base.clone()
                },
            ),
            (
                "그림자",
                Self {
                    outline: 0.03,
                    shadow: 0.08,
                    ..base
                },
            ),
        ]
    }

    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            size: within(self.size, 0.065, 0.02, 0.3),
            outline: within(self.outline, 0.0, 0.0, 0.2),
            shadow: within(self.shadow, 0.0, 0.0, 0.2),
            background: within(self.background, 0.0, 0.0, 1.0),
            bottom: within(self.bottom, 0.93, 0.0, 1.0),
            ..self.clone()
        }
    }
}

/// The length of the start of `text` that is `find` in small letters.
fn begins_with(text: &str, find: &str) -> Option<usize> {
    let mut left = find;
    for (at, letter) in text.char_indices() {
        if left.is_empty() {
            return Some(at);
        }
        for small in letter.to_lowercase() {
            left = left.strip_prefix(small)?;
        }
    }
    left.is_empty().then_some(text.len())
}

/// How long after it begins a word is certainly being said: what is heard before is within the error of a word time.
const INTO_WORD: Time = SECOND / 10;

impl Cue {
    /// How many words of `text` have a time of their own: none, or all but those of a translation.
    fn timed(&self) -> usize {
        let count = self.text.split_whitespace().count();
        if self.words.len() <= count { self.words.len() } else { 0 }
    }

    /// When the timed word `i` is being said, on the timeline. What follows a word up to the next one is mostly
    /// a pause, so this is near its beginning.
    fn said_at(&self, i: usize) -> Time {
        let begins = self.words[i];
        let ends = self.words.get(i + 1).copied().unwrap_or(self.duration);
        self.start + begins + ((ends - begins) / 2).clamp(0, INTO_WORD)
    }

    /// The text with only the words, counted from 0, that `keep` wants. Lines left without a word are gone.
    fn text_of(&self, keep: impl Fn(usize) -> bool) -> String {
        let mut word = 0..;
        let lines = self.text.lines().map(|line| {
            let kept = line.split_whitespace().filter(|_| word.next().is_some_and(&keep));
            kept.collect::<Vec<_>>().join(" ")
        });
        lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// Takes the words said in `from .. to` for which `gone` holds out of the text. False when it took all that is
    /// said, and only a translation is left at most.
    pub(crate) fn cut_words(&mut self, from: Time, to: Time, gone: impl Fn(&str) -> bool) -> bool {
        let said = |i| (from..to).contains(&self.said_at(i));
        // Asked first: a cut far from this cue does not read its text.
        if !(0..self.words.len()).any(said) || self.timed() == 0 {
            return true;
        }
        let words = self.text.split_whitespace().take(self.words.len()).enumerate();
        let gone: Vec<bool> = words.map(|(i, w)| said(i) && gone(w)).collect();
        if gone.contains(&true) {
            self.text = self.text_of(|i| gone.get(i) != Some(&true));
            let mut gone = gone.iter();
            self.words.retain(|_| gone.next() != Some(&true));
        }
        !self.words.is_empty()
    }

    /// The parts of the cue before and after `t`, each with the words said in it: as heard, or else by each word's
    /// share of the letters. A single word is said in both, and a translation, which has no times, is under both.
    fn split(&self, t: Time) -> (Self, Self) {
        let at = t - self.start;
        let (mut left, mut right) = (self.clone(), self.clone());
        left.duration = at;
        (right.start, right.duration) = (t, self.duration - at);
        right.words.iter_mut().for_each(|w| *w -= at);
        let timed = self.timed();
        // Two languages with no times: each line is cut on its own, or each half would get only one of them.
        let hangul = |line: &str| line.chars().any(|c| ('가'..='힣').contains(&c));
        let mut lines = self.text.lines();
        if timed == 0
            && let (Some(first), Some(second), None) = (lines.next(), lines.next(), lines.next())
            && hangul(first) != hangul(second)
        {
            let [a, b] = [first, second].map(|line| {
                Self {
                    text: line.to_owned(),
                    ..self.clone()
                }
                .split(t)
            });
            left.text = format!("{}\n{}", a.0.text, b.0.text);
            right.text = format!("{}\n{}", a.1.text, b.1.text);
            return (left, right);
        }
        let letters: Vec<usize> = self.text.split_whitespace().map(|w| w.chars().count()).collect();
        let count = if timed > 0 { timed } else { letters.len() };
        if count < 2 {
            return (left, right);
        }
        let before = if timed > 0 {
            (0..timed).filter(|&i| self.said_at(i) < t).count()
        } else {
            let twice = 2 * at as i128 * letters.iter().sum::<usize>() as i128;
            let mut used = 0;
            let middles = letters.iter().map(|n| {
                used += n;
                (2 * used - n) as i128 * self.duration as i128
            });
            middles.filter(|&middle| middle < twice).count()
        };
        // Neither part goes without a word.
        let before = before.clamp(1, count - 1);
        left.text = self.text_of(|i| i < before || i >= count);
        right.text = self.text_of(|i| i >= before);
        if timed > 0 {
            left.words.truncate(before);
            right.words.drain(..before);
        }
        (left, right)
    }

    /// Puts its times, those of its words included, where `map` says.
    pub(crate) fn remap(&mut self, map: impl Fn(Time) -> Time) {
        let (start, end) = (map(self.start), map(self.end()));
        for w in &mut self.words {
            *w = map(self.start + *w) - start;
        }
        (self.start, self.duration) = (start, end - start);
    }
}

impl Project {
    pub fn subtitle_at(&self, t: Time) -> Option<&Cue> {
        let i = self.subtitles.partition_point(|c| c.start <= t);
        self.subtitles.get(i.checked_sub(1)?).filter(|c| t < c.end())
    }

    /// A new cue at `at`, cut short at the next one. None where there already is one.
    pub fn add_cue(&mut self, at: Time, duration: Time, text: &str) -> Option<usize> {
        let start = self.rate.snap(at.max(0));
        if start >= CUE_LIMIT - 1 || self.subtitle_at(start).is_some() {
            return None;
        }
        let i = self.subtitles.partition_point(|c| c.start < start);
        let room = self.subtitles.get(i).map_or(CUE_LIMIT - 1, |c| c.start) - start;
        let duration = self.rate.snap(duration).max(self.rate.frame_time(1)).min(room);
        self.subtitles.insert(
            i,
            Cue {
                start,
                duration,
                text: text.to_owned(),
                words: Vec::new(),
                style: CueStyle::default(),
            },
        );
        Some(i)
    }

    /// New times and text for one cue, kept between its neighbours.
    pub fn set_cue(&mut self, index: usize, start: Time, end: Time, text: &str) {
        let frame = self.rate.frame_time(1);
        if index >= self.subtitles.len() {
            return;
        }
        let low = index.checked_sub(1).map_or(0, |i| self.subtitles[i].end());
        let high = self.subtitles.get(index + 1).map_or(CUE_LIMIT - 1, |c| c.start);
        let start = self.rate.snap(start).min(high - frame).max(low);
        let end = self.rate.snap(end).min(high).max(start + frame).min(high);
        let old = &self.subtitles[index];
        // Heard times belong to the words heard; a new start leaves them where they were said.
        let words = if old.text == text {
            old.words.iter().map(|w| w + old.start - start).collect()
        } else {
            Vec::new()
        };
        self.subtitles[index] = Cue {
            start,
            duration: end - start,
            text: text.to_owned(),
            words,
            style: old.style,
        };
    }

    /// Moves a cue, as near to `to` as its neighbours allow. Returns its new start.
    pub fn move_cue(&mut self, index: usize, to: Time) -> Option<Time> {
        let length = self.subtitles.get(index)?.duration;
        let low = index.checked_sub(1).map_or(0, |i| self.subtitles[i].end());
        let high = self.subtitles.get(index + 1).map_or(CUE_LIMIT - 1, |c| c.start) - length;
        let start = self.rate.snap(to.max(0)).min(high).max(low);
        self.subtitles[index].start = start;
        Some(start)
    }

    pub fn remove_cue(&mut self, index: usize) {
        if index < self.subtitles.len() {
            self.subtitles.remove(index);
        }
    }

    /// Puts `with` wherever a cue says `find`, in capital or small letters. A cue left without a word goes.
    /// Returns how many cues it changed.
    pub fn replace_in_cues(&mut self, find: &str, with: &str) -> usize {
        let find = find.to_lowercase();
        if find.is_empty() {
            return 0;
        }
        let mut changed = 0;
        self.subtitles.retain_mut(|cue| {
            let (mut text, mut rest) = (String::new(), cue.text.as_str());
            while let Some(letter) = rest.chars().next() {
                let found = begins_with(rest, &find);
                match found {
                    Some(_) => text.push_str(with),
                    None => text.push(letter),
                }
                rest = &rest[found.unwrap_or(letter.len_utf8())..];
            }
            if text == cue.text {
                return true;
            }
            changed += 1;
            // Heard times go by the count of the words: with as many as before they still fit.
            if text.split_whitespace().count() != cue.text.split_whitespace().count() {
                cue.words.clear();
            }
            cue.text = text;
            !cue.text.trim().is_empty()
        });
        changed
    }

    /// Cuts the cue under `t` in two there.
    pub fn split_cue(&mut self, t: Time) -> bool {
        let t = self.rate.snap(t);
        let Some(i) = self.subtitles.iter().position(|c| c.start < t && t < c.end()) else {
            return false;
        };
        let (left, right) = self.subtitles[i].split(t);
        self.subtitles[i] = left;
        self.subtitles.insert(i + 1, right);
        true
    }

    /// Makes one cue of this one and the next, shown from the start of the one to the end of the other, in the style
    /// of this one.
    pub fn merge_cue(&mut self, index: usize) -> bool {
        if index + 1 >= self.subtitles.len() {
            return false;
        }
        let next = self.subtitles.remove(index + 1);
        let cue = &mut self.subtitles[index];
        // Word times count from the first word on, so all words of this one need theirs.
        if cue.timed() == cue.text.split_whitespace().count() && next.timed() > 0 {
            let later = next.start - cue.start;
            cue.words.extend(next.words.iter().map(|w| w + later));
        } else {
            cue.words.clear();
        }
        let lines = cue.text.contains('\n') || next.text.contains('\n');
        let between = if lines { "\n" } else { " " };
        cue.text = format!("{}{between}{}", cue.text, next.text).trim().to_owned();
        cue.duration = next.end() - cue.start;
        true
    }

    /// Puts each line of a translation under the cue of the same number, so the subtitles show two languages.
    /// Only the text is used; the times stay the ones of this project.
    pub fn add_translation(&mut self, lines: &[Cue]) -> anyhow::Result<()> {
        anyhow::ensure!(
            lines.len() == self.subtitles.len(),
            "번역 {}개와 자막 {}개의 수가 다릅니다",
            lines.len(),
            self.subtitles.len()
        );
        for (cue, line) in self.subtitles.iter_mut().zip(lines) {
            cue.text = format!("{}\n{}", cue.text, line.text);
        }
        Ok(())
    }

    /// Replaces all cues, from outside: puts them in order and cuts each short at the next.
    pub fn set_cues(&mut self, mut cues: Vec<Cue>) {
        cues.retain(|c| c.start >= 0 && c.duration > 0 && c.start < CUE_LIMIT && c.duration < CUE_LIMIT);
        cues.sort_by_key(|c| c.start);
        // Two lines of one moment, as in a file with two languages, are one cue of two lines.
        cues.dedup_by(|next, first| {
            let same = next.start == first.start;
            if same {
                first.text += "\n";
                first.text += &next.text;
                first.duration = first.duration.max(next.duration);
            }
            same
        });
        for i in 1..cues.len() {
            let next = cues[i].start;
            let previous = &mut cues[i - 1];
            previous.duration = previous.duration.min(next - previous.start);
        }
        cues.retain(|c| c.duration > 0);
        self.subtitles = cues.into();
    }
}

/// The cues of a SubRip, WebVTT or SAMI file, told apart by what is in it, and how many entries had to be left out
/// because their times cannot be read.
pub fn read_cues(text: &str) -> anyhow::Result<(Vec<Cue>, usize)> {
    // The words of a SubRip file may say `<sync ` too, but only after a time.
    let sync = text.to_ascii_lowercase().find("<sync ");
    let smi = sync.is_some_and(|at| !text[..at].lines().any(srt::timed));
    if text.trim_start_matches('\u{feff}').starts_with("WEBVTT") {
        web::vtt::read(text)
    } else if smi {
        web::smi::read(text)
    } else {
        srt::read(text)
    }
}

/// The kinds of subtitle file that can be written.
#[derive(Clone, Copy, Debug)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
    Smi,
}

impl SubtitleFormat {
    pub const ALL: [Self; 3] = [Self::Srt, Self::Vtt, Self::Smi];

    pub fn name(self) -> &'static str {
        match self {
            Self::Srt => "SRT",
            Self::Vtt => "WebVTT",
            Self::Smi => "SMI",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Smi => "smi",
        }
    }

    /// The text of a file of this kind.
    pub fn write(self, cues: &[Cue]) -> String {
        match self {
            Self::Srt => srt::format(cues),
            Self::Vtt => web::vtt::format(cues),
            Self::Smi => web::smi::format(cues),
        }
    }
}

/// What stands between the `open` at the start of `text` and the `close` after it. None when another `open` comes first,
/// which also keeps a file of nothing but opening brackets from being read to its end for each.
fn enclosed(text: &str, open: char, close: char) -> Option<&str> {
    let text = text.strip_prefix(open)?;
    let end = text.find([open, close])?;
    text[end..].starts_with(close).then(|| &text[..end])
}

/// SubRip text.
pub mod srt {
    use super::Cue;
    use crate::{SECOND, Time};
    use anyhow::{Result, ensure};

    fn time(s: &str) -> Option<Time> {
        let s = s.trim();
        let end = s.find(|c: char| !c.is_ascii_digit() && c != ':').unwrap_or(s.len());
        let (clock, rest) = s.split_at(end);
        let mut parts = clock
            .split(':')
            .map(|p| p.parse::<i64>().ok().filter(|v| (0..100_000).contains(v)));
        // WebVTT leaves out the hours when there are none.
        let (h, m, s) = match (parts.next()??, parts.next()??, parts.next()) {
            (h, m, Some(s)) => (h, m, s?),
            (m, s, None) => (0, m, s),
        };
        // The digits after the point, as many as there are: ",5" is half a second.
        let rest = rest.strip_prefix([',', '.']).unwrap_or_default().trim_start();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let millis: i64 = format!("{digits:0<3.3}").parse().ok()?;
        Some((h * 3600 + m * 60 + s) * SECOND + millis * SECOND / 1000)
    }

    /// Whether the line says when an entry is shown.
    pub(super) fn timed(line: &str) -> bool {
        let sides = line.split_once("-->");
        sides.is_some_and(|(from, to)| time(from).and(time(to)).is_some())
    }

    /// How long the styling at the start of `text` is, if there is any: `<i>`, `</font>`, `{\an8}` and the like.
    fn markup(text: &str) -> Option<usize> {
        if text.starts_with("{\\") {
            return Some(super::enclosed(text, '{', '}')?.len() + 2);
        }
        let inside = super::enclosed(text, '<', '>')?;
        let name = inside
            .strip_prefix('/')
            .unwrap_or(inside)
            .trim_end()
            .to_ascii_lowercase();
        let known = matches!(name.as_str(), "i" | "b" | "u" | "s" | "font") || name.starts_with("font ");
        known.then_some(inside.len() + 2)
    }

    /// The words of an entry without the styling that `markup` finds, which is not drawn, and without the lines that
    /// held nothing else.
    fn plain(text: &str, markup: fn(&str) -> Option<usize>) -> String {
        let line = |mut rest: &str| {
            let mut plain = String::new();
            while let Some(at) = rest.find(['<', '{']) {
                let skipped = markup(&rest[at..]);
                plain += &rest[..at + usize::from(skipped.is_none())];
                rest = &rest[at + skipped.unwrap_or(1)..];
            }
            plain + rest
        };
        let lines = text.lines().map(line).filter(|l| !l.trim().is_empty());
        lines.collect::<Vec<_>>().join("\n").trim().to_owned()
    }

    pub fn parse(text: &str) -> Result<Vec<Cue>> {
        read(text).map(|(cues, _)| cues)
    }

    /// The cues, and how many entries had to be left out because their times cannot be read.
    pub fn read(text: &str) -> Result<(Vec<Cue>, usize)> {
        entries(text, markup, true)
    }

    /// `read` with the styling that `markup` finds left out. With `loose`, text after a blank line belongs to the cue
    /// before it.
    pub(super) fn entries(text: &str, markup: fn(&str) -> Option<usize>, loose: bool) -> Result<(Vec<Cue>, usize)> {
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        // A line of only spaces separates entries too, but not in WebVTT: YouTube's cues begin or end with one.
        let blank = |l: &str| loose && l.trim().is_empty();
        let mut lines: Vec<&str> = Vec::new();
        for l in text.lines() {
            // Some files leave out the blank line: a number with a time under it begins an entry all the same.
            if let [.., text, number] = lines[..]
                && loose
                && timed(l)
                && !text.is_empty()
                && number.trim().parse::<u32>().is_ok()
            {
                lines.insert(lines.len() - 1, "");
            }
            lines.push(if blank(l) { "" } else { l });
        }
        let text = lines.join("\n");
        let mut cues: Vec<Cue> = Vec::new();
        let mut skipped = 0;
        // Whether text without a time of its own, after a blank line, still belongs to the last cue.
        let mut open = false;
        for block in text.split("\n\n") {
            let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
            let Some((from, to)) = lines.next().and_then(|l| l.split_once("-->")) else {
                let more = block.trim();
                let number = more.chars().all(|c| c.is_ascii_digit());
                if let Some(cue) = cues.last_mut().filter(|_| open && !number) {
                    let more = plain(more, markup);
                    if !cue.text.is_empty() && !more.is_empty() {
                        cue.text.push('\n');
                    }
                    cue.text += &more;
                }
                continue;
            };
            let times = time(from).zip(time(to));
            open = loose && times.is_some();
            let Some((start, end)) = times else {
                skipped += 1;
                continue;
            };
            cues.push(Cue {
                start,
                duration: (end - start).max(0),
                text: plain(&lines.collect::<Vec<_>>().join("\n"), markup),
                words: Vec::new(),
                style: Default::default(),
            });
        }
        ensure!(!cues.is_empty(), "파일에 자막이 없습니다");
        Ok((cues, skipped))
    }

    pub fn format(cues: &[Cue]) -> String {
        let numbered = |(i, c): (usize, &Cue)| format!("{}\n{}", i + 1, entry(c, ',', &c.text));
        cues.iter().enumerate().map(numbered).collect()
    }

    /// When `cue` is shown, with this decimal `point`, `text` and a blank line.
    pub(super) fn entry(cue: &Cue, point: char, text: &str) -> String {
        let clock = |t: Time| {
            let ms = (t as i128 * 1000 + SECOND as i128 / 2) / SECOND as i128;
            format!(
                "{:02}:{:02}:{:02}{point}{:03}",
                ms / 3_600_000,
                ms / 60_000 % 60,
                ms / 1000 % 60,
                ms % 1000
            )
        };
        // A blank line would end the entry early, and a time in the text begin another.
        let text = text.replace('\r', "\n");
        let lines = text.lines().filter(|l| !l.trim().is_empty());
        let lines = lines.map(|l| {
            if timed(l) {
                l.replace("-->", "→")
            } else {
                l.to_owned()
            }
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        format!("{} --> {}\n{}\n\n", clock(cue.start), clock(cue.end()), text)
    }
}

/// The full JSON that `whisper-cli -ojf` writes next to its subtitles, in the same run.
pub mod whisper {
    use super::Cue;
    use crate::{SECOND, Time};
    use serde::Deserialize;

    /// What the recognition program is called.
    pub const PROGRAM: &str = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };

    #[derive(Deserialize)]
    struct Full {
        transcription: Vec<Segment>,
    }

    #[derive(Deserialize)]
    struct Segment {
        offsets: Span,
        tokens: Vec<Token>,
    }

    #[derive(Deserialize)]
    struct Token {
        text: String,
        offsets: Span,
    }

    /// Milliseconds.
    #[derive(Deserialize)]
    struct Span {
        from: Time,
    }

    /// Gives each cue that starts where a segment of `json` does the times its words begin. A token that starts
    /// with a space starts a word; "[_BEG_]" and the like are not said. A cue whose words do not match is left.
    pub fn add_word_times(cues: &mut [Cue], json: &[u8]) {
        // A token may end inside a letter, so the file is not always UTF-8. Spaces survive the repair.
        let Ok(full) = serde_json::from_str::<Full>(&String::from_utf8_lossy(json)) else {
            return;
        };
        let ms = |t: Time| t * (SECOND / 1000);
        for segment in full.transcription {
            let start = ms(segment.offsets.from);
            let Some(cue) = cues.iter_mut().find(|c| c.start == start) else {
                continue;
            };
            let said = segment.tokens.iter().filter(|t| !t.text.starts_with("[_"));
            let words: Vec<Time> = said
                .enumerate()
                .filter(|(i, t)| *i == 0 || t.text.starts_with(' '))
                .map(|(_, t)| ms(t.offsets.from) - start)
                .collect();
            // Without token times whisper writes -10 for each: in order and not before the cue, or not at all.
            let timed = words.first().is_some_and(|&w| w >= 0) && words.is_sorted();
            if timed && words.len() == cue.text.split_whitespace().count() {
                cue.words = words;
            }
        }
    }
}
