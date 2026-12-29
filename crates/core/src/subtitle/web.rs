//! WebVTT and SAMI (`.smi`), which write their text the way HTML does.

const NAMED: [(&str, char); 8] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", ' '),
    ("lrm", '\u{200e}'),
    ("rlm", '\u{200f}'),
];

/// The character at the start of `text`, which follows a `&`, and what comes after it.
fn character(text: &str) -> Option<(char, &str)> {
    if let Some(digits) = text.strip_prefix('#') {
        let (number, _) = digits.split_once(';')?;
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return Some((char::from_u32(code.ok()?)?, &digits[number.len()..]));
    }
    NAMED.iter().find_map(|&(name, c)| {
        let (start, rest) = text.split_at_checked(name.len())?;
        start.eq_ignore_ascii_case(name).then_some((c, rest))
    })
}

/// `&lt;` and the like as what they stand for. Some files leave out the semicolon of `&nbsp;`.
fn unescaped(text: &str) -> String {
    let mut parts = text.split('&');
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (c, rest) = character(part).map_or(('&', part), |(c, rest)| (c, rest.strip_prefix(';').unwrap_or(rest)));
        plain.push(c);
        plain += rest;
    }
    plain
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// How long the tag at the start of `text` is, if there is one: a comment, `<b>`, `</c>`, or the time of a word.
fn tag(text: &str) -> Option<usize> {
    if text.starts_with("<!--") {
        // No further than the next comment: without an end the file would be read to its own for each.
        let comment = text[1..].split("<!--").next()?;
        return Some(comment.find("-->")? + 4);
    }
    let inside = super::enclosed(text, '<', '>')?;
    let named = inside.starts_with(|c: char| c.is_ascii_alphabetic() || "/!".contains(c));
    let time = inside.contains(':') && inside.chars().all(|c| c.is_ascii_digit() || ".:".contains(c));
    (named || time).then_some(inside.len() + 2)
}

pub(super) mod vtt {
    use crate::{Cue, srt};
    use anyhow::Result;

    pub fn read(text: &str) -> Result<(Vec<Cue>, usize)> {
        // A block without a time is a comment or a style, not more of the cue before it.
        let (mut cues, skipped) = srt::entries(text, super::tag, false)?;
        for c in &mut cues {
            c.text = super::unescaped(&c.text);
        }
        Ok((cues, skipped))
    }

    pub fn format(cues: &[Cue]) -> String {
        let entries = cues.iter().map(|c| srt::entry(c, '.', &super::escaped(&c.text)));
        std::iter::once("WEBVTT\n\n".to_owned()).chain(entries).collect()
    }
}

pub(super) mod smi {
    use crate::{Cue, SECOND, Time};
    use anyhow::{Result, ensure};
    use std::collections::HashMap;

    const MS: Time = SECOND / 1000;
    /// How long the last text of a file that does not say when it goes is shown.
    const LAST: Time = 3 * SECOND;

    /// The text of one language from one moment on. No text ends the one before it.
    #[derive(Default)]
    struct Piece {
        /// None when it cannot be read.
        start: Option<Time>,
        class: String,
        text: String,
    }

    /// The value of `name` (in lower case) among the attributes of a tag.
    fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
        let at = tag.to_ascii_lowercase().find(name)?;
        let value = tag[at + name.len()..].trim_start().strip_prefix('=')?;
        value
            .trim_start()
            .trim_start_matches(['"', '\''])
            .split(['"', '\'', ' '])
            .next()
    }

    fn start(tag: &str) -> Option<Time> {
        let value = attribute(tag, "start")?;
        let digits = value.trim_end_matches(|c: char| !c.is_ascii_digit());
        let ms = digits.parse::<Time>().ok()?;
        (0..360_000_000_000).contains(&ms).then(|| ms * MS)
    }

    fn pieces(text: &str) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = Vec::new();
        let say = |pieces: &mut Vec<Piece>, text: &str| {
            if let Some(p) = pieces.last_mut() {
                p.text += text;
            }
        };
        let mut rest = text;
        while let Some(at) = rest.find('<') {
            // A new line in the file is only a space: `<br>` is the one that shows.
            say(&mut pieces, &rest[..at].replace(['\r', '\n'], " "));
            rest = &rest[at..];
            let Some(length) = super::tag(rest) else {
                say(&mut pieces, "<");
                rest = &rest[1..];
                continue;
            };
            let tag = &rest[1..length - 1];
            rest = &rest[length..];
            let name = tag
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default();
            match name.to_ascii_lowercase().as_str() {
                "sync" => pieces.push(Piece {
                    start: start(tag),
                    ..Default::default()
                }),
                "p" => {
                    let class = attribute(tag, "class").unwrap_or_default().to_ascii_lowercase();
                    match pieces.last_mut() {
                        Some(p) if p.class.is_empty() && p.text.trim().is_empty() => p.class = class,
                        Some(&mut Piece { start, .. }) => pieces.push(Piece {
                            start,
                            class,
                            text: String::new(),
                        }),
                        None => {}
                    }
                }
                "br" => say(&mut pieces, "\n"),
                _ => {}
            }
        }
        say(&mut pieces, rest);
        pieces
    }

    /// Each language of a file ends its own text. Two at one moment are left as two cues.
    pub fn read(text: &str) -> Result<(Vec<Cue>, usize)> {
        let pieces = pieces(text);
        let skipped = pieces.iter().filter(|p| p.start.is_none()).count();
        let mut timed: Vec<(Time, Piece)> = pieces.into_iter().filter_map(|p| Some((p.start?, p))).collect();
        timed.sort_by_key(|p| p.0);
        // From the end, when the next text after each begins: one at the same moment does not end it, and a text
        // without a language is of all of them.
        let (mut ends, mut any, mut next) = (Vec::new(), None, HashMap::<&str, Time>::new());
        for together in timed.chunk_by(|a, b| a.0 == b.0).rev() {
            for (_, piece) in together.iter().rev() {
                let of = |class: &str| next.get(class).copied();
                ends.push(match piece.class.as_str() {
                    "" => any,
                    class => of(class).into_iter().chain(of("")).min(),
                });
            }
            for (start, piece) in together {
                next.insert(&piece.class, *start);
                any = Some(*start);
            }
        }
        let mut cues = Vec::new();
        for ((start, piece), end) in timed.iter().zip(ends.into_iter().rev()) {
            let line = |l: &str| super::unescaped(l).split_whitespace().collect::<Vec<_>>().join(" ");
            let lines = piece.text.lines().map(line).filter(|l| !l.is_empty());
            let text = lines.collect::<Vec<_>>().join("\n");
            if text.is_empty() {
                continue;
            }
            cues.push(Cue {
                start: *start,
                duration: end.map_or(LAST, |end| end - start),
                text,
                words: Vec::new(),
                style: Default::default(),
            });
        }
        ensure!(!cues.is_empty(), "파일에 자막이 없습니다");
        Ok((cues, skipped))
    }

    /// The mark at the start tells players that the file is not in CP949, which `.smi` files usually are.
    const HEAD: &str = "\u{feff}<SAMI>\n<HEAD>\n<STYLE TYPE=\"text/css\">\n<!--\n\
        P { font-family: sans-serif; text-align: center; }\n\
        .KRCC { Name: Korean; lang: ko-KR; SAMIType: CC; }\n-->\n</STYLE>\n</HEAD>\n<BODY>\n";

    pub fn format(cues: &[Cue]) -> String {
        let ms = |t: Time| (t + MS / 2) / MS;
        let line = |at: Time, text: &str| format!("<SYNC Start={at}><P Class=KRCC>{text}\n");
        let mut file = HEAD.to_owned();
        for (i, c) in cues.iter().enumerate() {
            let text = super::escaped(&c.text);
            let text: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            file += &line(ms(c.start), &text.join("<br>"));
            // The next one ends it when nothing is in between.
            if cues.get(i + 1).is_none_or(|n| ms(n.start) > ms(c.end())) {
                file += &line(ms(c.end()), "&nbsp;");
            }
        }
        file + "</BODY>\n</SAMI>\n"
    }
}
