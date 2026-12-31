//! The timeline as OpenTimelineIO, which other editors open: <https://opentimelineio.readthedocs.io>.
//! What the format has no place for stays behind: colour, framing, volume, fades and subtitles.
use crate::{Clip, Generated, MarkerColor, NORMAL, Project, Rate, SECOND, Time, Track, TrackKind, TransitionKind};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// About the most bytes written. The format has no way to say "the same again": a sequence is there once for each use.
const MOST: usize = 200_000_000;

impl Project {
    /// The whole timeline as the text of an `.otio` file.
    pub fn otio(&self, name: &str) -> Result<String> {
        ensure!(
            self.written(TrackKind::Video)
                .saturating_add(self.written(TrackKind::Audio))
                <= MOST,
            "타임라인이 너무 커서 OTIO로 내보낼 수 없습니다. 클립이나 중첩을 줄이고 다시 시도하세요"
        );
        let timeline = json!({
            "OTIO_SCHEMA": "Timeline.1",
            "name": name,
            "global_start_time": null,
            "metadata": {},
            "tracks": self.stack("tracks", None),
        });
        Ok(format!("{timeline:#}"))
    }

    /// About how many bytes `stack` makes of the tracks of a kind, without making them. Counted like `unfolded`.
    fn written(&self, kind: TrackKind) -> usize {
        // A name is written more than once, and what is not a plain letter takes several bytes.
        let text = |bytes: usize| bytes.saturating_mul(4);
        let inside = self.media.iter().map(|m| {
            let size = match &m.generated {
                Some(Generated::Sequence(inner)) => inner.written(kind),
                Some(Generated::Title(title)) => text(title.text.len()),
                Some(Generated::Adjustment) | None => text(m.path.as_os_str().len()),
            };
            (m.id, size)
        });
        let inside: HashMap<u32, usize> = inside.collect();
        let markers = self.markers.iter().map(|m| 1_000 + text(m.note.len())).sum();
        let clips = self.tracks.iter().filter(|t| t.kind == kind).flat_map(|t| &t.clips);
        clips.fold(markers, |sum: usize, c| {
            sum.saturating_add(2_000)
                .saturating_add(inside.get(&c.media).copied().unwrap_or(0))
        })
    }

    /// The tracks on top of each other, bottom first. A nested sequence is one clip for its picture and one for its
    /// sound, and each holds the tracks of its own kind alone.
    fn stack(&self, name: &str, only: Option<TrackKind>) -> Value {
        let heard: Vec<usize> = self.heard_tracks().map(|(i, _)| i).collect();
        let tracks = self.tracks.iter().enumerate();
        let tracks = tracks.filter(|(_, t)| only.is_none_or(|kind| t.kind == kind));
        let children: Vec<Value> = tracks
            .map(|(i, track)| {
                let (kind, on) = match track.kind {
                    TrackKind::Video => ("Video", !track.muted),
                    TrackKind::Audio => ("Audio", heard.contains(&i)),
                };
                let mut item = item("Track.1", kind, None);
                item["kind"] = kind.into();
                item["enabled"] = on.into();
                item["children"] = self.children(track).into();
                item
            })
            .collect();
        let markers = self.markers.iter().map(|m| {
            json!({
                "OTIO_SCHEMA": "Marker.2",
                "name": m.note,
                "color": match m.color {
                    MarkerColor::Yellow => "YELLOW",
                    MarkerColor::Red => "RED",
                    MarkerColor::Green => "GREEN",
                    MarkerColor::Blue => "BLUE",
                    MarkerColor::Purple => "PURPLE",
                },
                "marked_range": range(self.rate, m.at, self.rate.frame_time(1)),
                "metadata": {},
            })
        });
        let mut stack = item("Stack.1", name, None);
        stack["markers"] = markers.collect();
        stack["children"] = children.into();
        stack
    }

    /// The clips of a track with the gaps and transitions between them.
    fn children(&self, track: &Track) -> Vec<Value> {
        let mut children = Vec::new();
        let mut end = 0;
        for clip in &track.clips {
            if clip.start > end {
                children.push(self.gap(clip.start - end));
            }
            // Two sounds cross over only where they touch. A picture also comes in over nothing.
            let touches = clip.start == end && !children.is_empty();
            if let Some(t) = clip.transition.filter(|_| touches || track.kind == TrackKind::Video) {
                children.push(json!({
                    "OTIO_SCHEMA": "Transition.1",
                    "name": format!("{:?}", t.kind),
                    "transition_type": match t.kind {
                        TransitionKind::Dissolve => "SMPTE_Dissolve",
                        // The only other type that the format names.
                        _ => "Custom_Transition",
                    },
                    // The clip before plays on under the start of this one.
                    "in_offset": time(self.rate, 0),
                    "out_offset": time(self.rate, t.duration.min(clip.duration)),
                    "metadata": {},
                }));
            }
            children.push(self.item_of(clip, track.kind));
            end = clip.end();
        }
        children
    }

    fn gap(&self, length: Time) -> Value {
        item("Gap.1", "", Some(range(self.rate, 0, length)))
    }

    fn item_of(&self, clip: &Clip, kind: TrackKind) -> Value {
        // A frozen sound is silence, and an adjustment layer would be an empty picture over everything elsewhere.
        let Some(media) = self
            .media(clip.media)
            .filter(|m| m.generated != Some(Generated::Adjustment) && (kind == TrackKind::Video || clip.audible()))
        else {
            return self.gap(clip.duration);
        };
        // As long as on the timeline: the effect says how much of the source that takes.
        let shown = range(self.rate, clip.source_in, clip.duration);
        let file_name = media.path.file_name().unwrap_or_default().to_string_lossy();
        let mut made = match &media.generated {
            Some(Generated::Sequence(inner)) => {
                let mut stack = inner.stack("중첩", Some(kind));
                stack["source_range"] = shown;
                stack
            }
            Some(Generated::Title(title)) => {
                let generator = json!({
                    "OTIO_SCHEMA": "GeneratorReference.1",
                    "name": "",
                    "generator_kind": "Title",
                    "parameters": { "text": title.text },
                    "available_range": null,
                    "metadata": {},
                });
                clip_of(&title.text, shown, generator)
            }
            Some(Generated::Adjustment) | None => {
                let file = json!({
                    "OTIO_SCHEMA": "ExternalReference.1",
                    "name": file_name,
                    "target_url": url(&media.path),
                    "available_range": (!media.is_still()).then(|| range(self.rate, 0, media.duration)),
                    "metadata": {},
                });
                let mut made = clip_of(&file_name, shown, file);
                if kind == TrackKind::Audio {
                    // The format has no field for which sound of the file it is.
                    made["metadata"] = json!({ "one": { "audio_stream": clip.stream } });
                }
                made
            }
        };
        if media.duration > 0
            && let Some(effect) = speed(clip)
        {
            made["effects"] = json!([effect]);
        }
        made
    }
}

/// What every part of a timeline has.
fn item(schema: &str, name: &str, shown: Option<Value>) -> Value {
    json!({
        "OTIO_SCHEMA": schema,
        "name": name,
        "source_range": shown,
        "effects": [],
        "markers": [],
        "enabled": true,
        "metadata": {},
    })
}

fn clip_of(name: &str, shown: Value, media: Value) -> Value {
    let mut clip = item("Clip.2", name, Some(shown));
    clip["media_references"] = json!({ "DEFAULT_MEDIA": media });
    clip["active_media_reference_key"] = "DEFAULT_MEDIA".into();
    clip
}

/// The effect of a clip that does not run as it was recorded. A ramp, which the format does not know, becomes the
/// even speed over the same source.
fn speed(clip: &Clip) -> Option<Value> {
    let speed = clip.ramp.map_or(f64::from(clip.speed), |end| {
        (f64::from(clip.speed) + f64::from(end)) / 2.0
    });
    let (schema, name) = match clip.speed {
        NORMAL if clip.ramp.is_none() => return None,
        0 => ("FreezeFrame.1", "FreezeFrame"),
        _ => ("LinearTimeWarp.1", "LinearTimeWarp"),
    };
    Some(json!({
        "OTIO_SCHEMA": schema,
        "name": "",
        "effect_name": name,
        "time_scalar": speed / f64::from(NORMAL),
        "metadata": {},
    }))
}

fn range(rate: Rate, start: Time, length: Time) -> Value {
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": time(rate, start),
        "duration": time(rate, length),
    })
}

/// In frames of `rate`: a whole number on a frame, a fraction where footage begins or ends between two.
fn time(rate: Rate, t: Time) -> Value {
    let per_second = f64::from(rate.num) / f64::from(rate.den);
    let frames = if rate.floor(t) == t {
        rate.frame_at(t) as f64
    } else {
        t as f64 / SECOND as f64 * per_second
    };
    json!({ "OTIO_SCHEMA": "RationalTime.1", "value": frames, "rate": per_second })
}

/// `path` as a `file:` address.
fn url(path: &Path) -> String {
    use std::fmt::Write;
    let path = path.to_string_lossy();
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    };
    // `//server/share` names its host, `/home` and `C:/` have none.
    let mut url = match path.as_bytes() {
        [b'/', b'/', ..] => "file:".to_owned(),
        [b'/', ..] => "file://".to_owned(),
        _ => "file:///".to_owned(),
    };
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-_.~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    url
}
