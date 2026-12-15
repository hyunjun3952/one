//! The media list: import, folders, search, proxies and finding moved files.
use crate::{App, stored_path};
use eframe::egui::{self, Color32};
use one_core::{Media, SECOND, Time};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Results of background work on imported media.
pub enum Finished {
    Thumbnail(u32, u64, egui::ColorImage),
    Peaks(u32, u64, u32, Vec<u8>),
    Proxy(u32),
    /// A picture of the timeline was written, or why not.
    Saved(PathBuf, Result<(), String>),
}

/// What was asked for of a file: from which path, by which analysis, and whether the file was missing then.
pub(crate) struct Analyzed {
    pub path: PathBuf,
    pub run: u64,
    pub missing: bool,
}

/// FNV-1a. The names must stay the same from one build to the next, which `DefaultHasher` does not promise.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Where the proxy of a file lives. A file that changes gets a new one.
fn proxy_path(data: &Path, source: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(source).ok()?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let mut key = source.as_os_str().as_encoded_bytes().to_vec();
    key.extend(meta.len().to_le_bytes());
    key.extend(modified.map_or(0, |d| d.as_nanos()).to_le_bytes());
    Some(data.join("proxies").join(format!("{:016x}.mp4", fnv(&key))))
}

/// A proxy no open project has used for this long is deleted. It can be made again.
const PROXY_KEPT: Duration = Duration::from_secs(90 * 24 * 3600);

/// The file time of a proxy says when it was last used.
pub(crate) fn prune_proxies(data: &Path) {
    let Ok(found) = std::fs::read_dir(data.join("proxies")) else {
        return;
    };
    for entry in found.flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > PROXY_KEPT));
        if old && path.extension().is_some_and(|e| e == "mp4") {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn used_now(proxy: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(proxy) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// The moments pictured for a file: one for about every ten seconds, at most 48.
fn strip_times(duration: Time) -> Vec<Time> {
    let count = (duration / (10 * SECOND)).clamp(1, 48);
    let step = duration / count;
    (0..count).map(|i| i * step + SECOND.min(step / 2)).collect()
}

/// Which of the `count` pictures covers this source time.
pub fn strip_index(source: Time, duration: Time, count: usize) -> usize {
    let step = (duration / count.max(1) as Time).max(1);
    ((source / step).max(0) as usize).min(count.saturating_sub(1))
}

/// How many pictures a file of this length gets.
pub fn strip_len(duration: Time) -> usize {
    strip_times(duration).len()
}

/// The order of the entries in the media list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Order {
    /// The order of import.
    #[default]
    Added,
    Name,
    /// Longest first.
    Length,
}

impl Order {
    const ALL: [Order; 3] = [Order::Added, Order::Name, Order::Length];

    fn label(self) -> &'static str {
        match self {
            Order::Added => "가져온 순서",
            Order::Name => "이름",
            Order::Length => "긴 것부터",
        }
    }

    fn sort(self, media: &mut [&Media]) {
        match self {
            Order::Added => {}
            Order::Name => media.sort_by_cached_key(|m| m.path.file_name().map(|n| n.to_string_lossy().to_lowercase())),
            Order::Length => media.sort_by_key(|m| std::cmp::Reverse(m.duration)),
        }
    }
}

enum Click {
    Append(u32),
    Overlay(u32),
    Proxy(u32),
    Relink(u32),
    Bin(u32, String),
    Remove(u32),
    Source(u32),
}

impl App {
    /// Adds files to the media list. The first file of an empty timeline goes straight onto it.
    pub fn import(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let path = stored_path(path);
            // A file rendered again under the same name is read again.
            let known = self.editor.project.media.iter().find(|m| m.path == path);
            let known = known.map(|m| (m.id, m.duration, m.video.clone(), m.audio_streams));
            let probed = one_media::probe(&path);
            if let (Ok(_), Some((id, ..))) = (&probed, &known) {
                self.forget(*id);
            }
            match probed {
                Ok(info)
                    if let Some((id, duration, video, streams)) = known
                        && (duration, &video, streams) != (info.duration, &info.video, info.audio_streams) =>
                {
                    self.relink(id, path);
                }
                Ok(info) => self.editor.edit(|p| {
                    let empty = p.duration() == 0;
                    let id = p.add_media(path, info.duration, info.video, info.audio_streams);
                    if empty {
                        p.append(id);
                    }
                }),
                Err(e) => self.fail(format!("가져올 수 없습니다: {e:#}")),
            }
        }
    }

    /// A file may have changed under its name: everything read from it is read again.
    fn forget(&mut self, media: u32) {
        self.pause();
        self.library.analyzed.remove(&media);
        self.drop_analysis(media);
        self.preview.reopen();
        self.angle_grid = None;
        self.requested = None;
    }

    fn drop_analysis(&mut self, media: u32) {
        self.library.thumbnails.remove(&media);
        self.library.peaks.retain(|key, _| key.0 != media);
        self.silences = None;
    }

    fn relink(&mut self, media: u32, path: PathBuf) {
        let path = stored_path(path);
        let mut result = one_media::probe(&path).map(|_| ());
        if result.is_ok() {
            self.pause();
            self.editor.edit(|p| {
                result = one_media::probe(&path)
                    .and_then(|i| p.relink(media, path.clone(), i.duration, i.video, i.audio_streams));
            });
        }
        match result {
            Ok(()) => {
                self.forget(media);
                self.message = format!("다시 연결했습니다: {}", path.display());
            }
            Err(e) => self.fail(format!("다시 연결할 수 없습니다: {e:#}")),
        }
    }

    /// Which media the preview shows through a proxy.
    pub fn refresh_proxies(&mut self) {
        let found = self.editor.project.media.iter().filter_map(|m| {
            let proxy = proxy_path(&self.data, &m.path)?;
            if !proxy.exists() {
                return None;
            }
            // Used by the open project, watched through or not.
            used_now(&proxy);
            self.proxy.on.then_some((m.id, proxy))
        });
        self.proxy.ready = Arc::new(found.collect());
        self.requested = None;
    }

    pub(crate) fn make_proxy(&mut self, ctx: &egui::Context, media: u32) {
        let Some(source) = self.editor.project.media(media).map(|m| m.path.clone()) else {
            return;
        };
        let Some(target) = proxy_path(&self.data, &source) else {
            return;
        };
        self.proxy.making.insert(media);
        let quitting = self.workers.quitting.clone();
        let (jobs, ctx, errors) = (self.jobs.0.clone(), ctx.clone(), self.errors.clone());
        self.workers.proxying.push(move || {
            let result = std::fs::create_dir_all(target.parent().unwrap())
                .map_err(anyhow::Error::from)
                .and_then(|()| one_media::make_proxy(&source, &target, |_| !quitting.load(Relaxed)));
            if let Err(e) = result
                && !quitting.load(Relaxed)
            {
                *errors.lock().unwrap() = Some(format!("프록시를 만들지 못했습니다: {e:#}"));
            }
            let _ = jobs.send(Finished::Proxy(media));
            ctx.request_repaint();
        });
    }

    /// Drops the background work that has not started. A decoder or encoder at work is waited for at exit.
    pub(crate) fn end_lines(&mut self) {
        for line in [&mut self.workers.pictures, &mut self.workers.proxying] {
            self.workers.decoding.push(std::mem::take(line).end());
        }
        // Sound only, no video decoder: may outlive the window.
        std::mem::take(&mut self.workers.waves).end();
    }

    /// Thumbnails and waveforms are made in the background, once per file.
    pub fn analyze(&mut self, ctx: &egui::Context) {
        let mut new = false;
        // A missing file is looked for again on every frame, and analysed once it is there (a drive plugged in).
        let changed: Vec<Media> = self
            .editor
            .project
            .media
            .iter()
            .filter(|m| {
                m.generated.is_none()
                    && self
                        .library
                        .analyzed
                        .get(&m.id)
                        .is_none_or(|a| a.path != m.path || a.missing && m.path.exists())
            })
            .cloned()
            .collect();
        for m in changed {
            // The id had another file before: after a relink, or an undo and a new import.
            self.drop_analysis(m.id);
            self.library.analyses += 1;
            let run = self.library.analyses;
            let missing = !m.path.exists();
            self.library.analyzed.insert(
                m.id,
                Analyzed {
                    path: m.path.clone(),
                    run,
                    missing,
                },
            );
            new = true;
            let (jobs, ctx, errors) = (self.jobs.0.clone(), ctx.clone(), self.errors.clone());
            if missing {
                *errors.lock().unwrap() = Some(format!("파일이 없습니다: {}", m.path.display()));
                continue;
            }
            if m.video.is_some() {
                let (path, id, jobs, ctx) = (m.path.clone(), m.id, jobs.clone(), ctx.clone());
                let (times, quitting) = (strip_times(m.duration), self.workers.quitting.clone());
                self.workers.pictures.push(move || {
                    // A file whose pictures cannot be read still edits: it just has none.
                    let _ = one_media::thumbnails(&path, &times, |w, h, rgb| {
                        let image = egui::ColorImage::from_rgb([w as usize, h as usize], &rgb);
                        let _ = jobs.send(Finished::Thumbnail(id, run, image));
                        ctx.request_repaint();
                        !quitting.load(Relaxed)
                    });
                });
            }
            self.workers.waves.push(move || {
                for stream in 0..m.audio_streams {
                    if let Ok(peaks) = one_media::peaks(&m.path, stream) {
                        let _ = jobs.send(Finished::Peaks(m.id, run, stream, peaks));
                        ctx.request_repaint();
                    }
                }
            });
        }
        while let Ok(job) = self.jobs.1.try_recv() {
            // A thread started before the file changed still sends what it read then.
            let current = |id: u32, run: u64| self.library.analyzed.get(&id).is_some_and(|a| a.run == run);
            match job {
                Finished::Thumbnail(id, run, _) | Finished::Peaks(id, run, ..) if !current(id, run) => {}
                Finished::Thumbnail(id, _, image) => {
                    let strip = self.library.thumbnails.entry(id).or_default();
                    let name = format!("thumb{id}-{}", strip.len());
                    strip.push(ctx.load_texture(name, image, Default::default()));
                }
                Finished::Peaks(media, _, stream, peaks) => {
                    self.library.peaks.insert((media, stream), peaks);
                    self.silences = None;
                }
                Finished::Saved(path, Ok(())) => self.message = format!("저장했습니다: {}", path.display()),
                Finished::Saved(_, Err(e)) => self.fail(format!("저장하지 못했습니다: {e}")),
                Finished::Proxy(media) => {
                    self.proxy.making.remove(&media);
                    new = true;
                }
            }
        }
        if new {
            self.refresh_proxies();
        }
    }

    fn media_entry(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            // Drag the picture or the name onto the timeline to lay it there (see `Timeline::take_drop`).
            // Not the whole card: a hand that moves while clicking a button would drag instead.
            // A file that is gone cannot be laid on the timeline.
            if m.path.exists() {
                let source = ui.scope_id().with(("media", m.id));
                ui.dnd_drag_source(source, m.id, |ui| self.media_face(ui, m));
            } else {
                self.media_face(ui, m);
            }
            self.media_buttons(ui, m, click);
        });
    }

    /// The picture, name and length of a file.
    fn media_face(&self, ui: &mut egui::Ui, m: &Media) {
        ui.vertical(|ui| {
            if let Some(t) = self.library.thumbnails.get(&m.id).and_then(|s| s.first()) {
                let width = ui.available_width();
                let size = egui::vec2(width, width / t.aspect_ratio());
                ui.add(egui::Image::new(t).fit_to_exact_size(size).corner_radius(4));
            }
            let name = m.path.file_name().unwrap_or_default().to_string_lossy();
            let seconds = m.duration / SECOND;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let length = if m.is_still() {
                        "이미지".to_owned()
                    } else {
                        crate::chrome::min_sec(seconds)
                    };
                    crate::chrome::digits(ui, &length, 12.0, ui.visuals().weak_text_color());
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // Not selectable: a press on the name is the start of a drag.
                        ui.add(egui::Label::new(name).truncate().selectable(false))
                            .on_hover_text(m.path.display().to_string());
                    });
                });
            });
        });
    }

    fn media_buttons(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        if !m.path.exists() {
            ui.colored_label(Color32::LIGHT_RED, "파일 없음");
            if ui.button("다시 연결").clicked() {
                *click = Some(Click::Relink(m.id));
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("타임라인에 추가")
                .on_hover_text("타임라인 끝에 붙이기")
                .clicked()
            {
                *click = Some(Click::Append(m.id));
            }
            if ui
                .button("위에 겹치기")
                .on_hover_text("재생 위치의 위 트랙에 올리기")
                .clicked()
            {
                *click = Some(Click::Overlay(m.id));
            }
            if !m.is_still() && ui.button("원본 보기").on_hover_text("일부 구간만 골라 넣기").clicked() {
                *click = Some(Click::Source(m.id));
            }
            if self.proxy.making.contains(&m.id) {
                ui.spinner();
            }
        });
        egui::CollapsingHeader::new("더 보기 (프록시, 폴더)")
            .id_salt(("more", m.id))
            .show(ui, |ui| self.media_more(ui, m, click));
    }

    /// The proxy and the folder of a file, which are not needed often.
    fn media_more(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        if m.video.is_none() || m.is_still() || self.proxy.making.contains(&m.id) {
        } else if proxy_path(&self.data, &m.path).is_some_and(|p| p.exists()) {
            ui.weak("프록시 있음");
        } else if ui
            .button("프록시 만들기")
            .on_hover_text("탐색이 느린 영상을 위한 작은 복사본")
            .clicked()
        {
            *click = Some(Click::Proxy(m.id));
        }
        // The typed folder name is kept aside until Enter, so the entry does not jump while typing.
        let id = ui.scope_id().with(("bin", m.id));
        let mut bin = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| m.bin.clone());
        let field = ui.add(egui::TextEdit::singleline(&mut bin).hint_text("폴더"));
        if field.lost_focus() && bin != m.bin {
            *click = Some(Click::Bin(m.id, bin.clone()));
        }
        if field.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, bin));
        } else {
            ui.data_mut(|d| d.remove_temp::<String>(id));
        }
        let used = self.editor.project.clips().any(|c| c.media == m.id);
        if ui
            .add_enabled(!used, egui::Button::new("목록에서 제거"))
            .on_disabled_hover_text("타임라인의 클립이 쓰고 있습니다")
            .clicked()
        {
            *click = Some(Click::Remove(m.id));
        }
    }

    pub fn media_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("미디어");
        // Or the panel shrinks to its heading while there is nothing in it.
        ui.take_available_width();
        if self.editor.project.media.is_empty() {
            ui.weak("가져온 파일이 여기에 모입니다.");
        }
        if !self.editor.project.media.is_empty() {
            ui.add(egui::TextEdit::singleline(&mut self.library.search).hint_text("이름 검색"));
            egui::ComboBox::from_id_salt("media-order")
                .selected_text(self.library.order.label())
                .show_ui(ui, |ui| {
                    for order in Order::ALL {
                        ui.selectable_value(&mut self.library.order, order, order.label());
                    }
                });
        }
        let mut click = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut bins: BTreeMap<&str, Vec<&Media>> = BTreeMap::new();
            for m in self.editor.project.search_media(&self.library.search) {
                bins.entry(&m.bin).or_default().push(m);
            }
            for (bin, mut media) in bins {
                self.library.order.sort(&mut media);
                let mut entries = |ui: &mut egui::Ui| {
                    for &m in &media {
                        self.media_entry(ui, m, &mut click);
                    }
                };
                if bin.is_empty() {
                    entries(ui);
                } else {
                    egui::CollapsingHeader::new(bin).default_open(true).show(ui, entries);
                }
            }
        });
        match click {
            Some(Click::Append(id)) => self.editor.edit(|p| {
                p.append(id);
            }),
            Some(Click::Overlay(id)) => {
                let at = self.playhead;
                self.editor.edit(|p| {
                    p.overlay(id, at);
                });
            }
            Some(Click::Proxy(id)) => self.make_proxy(ui.ctx(), id),
            Some(Click::Relink(id)) => {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.relink(id, path);
                }
            }
            Some(Click::Bin(id, bin)) => self.editor.edit(|p| p.set_bin(id, &bin)),
            Some(Click::Remove(id)) => self.editor.edit(|p| {
                p.remove_media(id);
            }),
            Some(Click::Source(id)) => self.open_source(id),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_ordered_by_name_or_by_length_and_keeps_import_order_otherwise() {
        let file = |id: u32, name: &str, seconds: i64| Media {
            id,
            path: name.into(),
            duration: seconds * SECOND,
            video: None,
            audio_streams: 1,
            bin: String::new(),
            generated: None,
            matte: None,
        };
        let all = [file(1, "b.mp4", 5), file(2, "C.mp4", 50), file(3, "a.mp4", 20)];
        let ids = |order: Order| {
            let mut list: Vec<&Media> = all.iter().collect();
            order.sort(&mut list);
            list.iter().map(|m| m.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(Order::Added), [1, 2, 3]);
        assert_eq!(ids(Order::Name), [3, 1, 2]);
        assert_eq!(ids(Order::Length), [2, 3, 1]);
    }

    #[test]
    fn a_proxy_unused_for_months_is_deleted_and_a_used_one_is_not() {
        let data = crate::tests::support::data_dir("prune");
        std::fs::create_dir_all(data.join("proxies")).unwrap();
        let [old, used, new] = ["a.mp4", "b.mp4", "c.mp4"].map(|n| data.join("proxies").join(n));
        let long_ago = SystemTime::now() - PROXY_KEPT - Duration::from_secs(60);
        for path in [&old, &used, &new] {
            std::fs::write(path, b"x").unwrap();
        }
        for path in [&old, &used] {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(long_ago).unwrap();
        }
        used_now(&used);
        prune_proxies(&data);
        assert!(!old.exists() && used.exists() && new.exists());
        assert_eq!(fnv(b"a"), 0xaf63_dc4c_8601_ec8c);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_proxy_of_the_open_project_counts_as_used_with_proxies_off() {
        let data = crate::tests::support::data_dir("off");
        std::fs::create_dir_all(data.join("proxies")).unwrap();
        let source = data.join("a.mp4");
        std::fs::write(&source, b"x").unwrap();
        let mut app = App::new(&egui::Context::default(), data.clone());
        app.editor.edit(|p| {
            p.add_media(source.clone(), SECOND, None, 1);
        });
        let proxy = proxy_path(&data, &source).unwrap();
        std::fs::write(&proxy, b"x").unwrap();
        let file = std::fs::File::options().write(true).open(&proxy).unwrap();
        file.set_modified(SystemTime::now() - PROXY_KEPT - Duration::from_secs(60))
            .unwrap();
        app.proxy.on = false;
        app.refresh_proxies();
        prune_proxies(&data);
        assert!(proxy.exists() && app.proxy.ready.is_empty());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn the_filmstrip_shows_the_frame_nearest_the_source_time() {
        for seconds in [1, 20, 95, 3600] {
            let duration = seconds * SECOND;
            let times = strip_times(duration);
            assert!((1..=48).contains(&times.len()), "{seconds}");
            for (i, &t) in times.iter().enumerate() {
                assert!(t < duration);
                assert_eq!(strip_index(t, duration, times.len()), i, "{seconds}");
            }
            assert_eq!(strip_index(duration, duration, times.len()), times.len() - 1);
        }
    }
}
