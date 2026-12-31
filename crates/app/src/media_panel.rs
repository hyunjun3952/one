//! The media list: import, folders, search, proxies and finding moved files.
use crate::job::Job;
use crate::sync::Locked;
use crate::{App, stored_path};
use eframe::egui::{self, Color32};
use one_core::{Media, Project, SECOND, Time};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Results of background work on imported media.
pub enum Finished {
    Thumbnail(u32, u64, egui::ColorImage),
    Peaks(u32, u64, u32, Vec<u8>),
    /// A proxy is done with, and why the GPU's encoder was given up for it, if it was.
    Proxy(u32, PathBuf, Option<String>),
    /// A picture of the timeline was written, or why not.
    Saved(PathBuf, Result<(), String>),
}

/// The files asked about and whether each is gone.
type Looked = Result<Vec<(PathBuf, bool)>, String>;

/// Which files are gone. The disk is asked on a thread every second: a network drive that is off answers only
/// after many, and the list asks on every frame.
#[derive(Default)]
pub(crate) struct Gone {
    paths: HashSet<PathBuf>,
    asked: Option<Instant>,
    answer: Option<Job<Looked>>,
}

impl Gone {
    pub(crate) fn has(&self, m: &Media) -> bool {
        self.paths.contains(&m.path)
    }

    fn set(&mut self, path: PathBuf, gone: bool) {
        if gone {
            self.paths.insert(path);
        } else {
            self.paths.remove(&path);
        }
    }

    fn look(&mut self, media: &[Media], ctx: &egui::Context) {
        if let Some(answer) = &self.answer {
            let Some(found) = answer.take() else { return };
            for (path, gone) in found.into_iter().flatten() {
                self.set(path, gone);
            }
            (self.answer, self.asked) = (None, Some(Instant::now()));
        }
        if self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let files = media.iter().filter(|m| m.generated.is_none());
        let asked: Vec<(PathBuf, bool)> = files.map(|m| (m.path.clone(), self.has(m))).collect();
        if asked.is_empty() {
            return;
        }
        let job = Job::default();
        let (worker, ctx) = (job.worker(), ctx.clone());
        self.answer = Some(job);
        // Not joined on exit: a drive that is off may take minutes.
        std::thread::spawn(move || {
            let mut changed = false;
            worker.run(|| {
                let found: Vec<(PathBuf, bool)> = asked.iter().map(|(p, _)| (p.clone(), !p.exists())).collect();
                changed = found != asked;
                Ok(found)
            });
            if changed {
                ctx.request_repaint();
            }
        });
    }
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
    // These can have clear parts, and older versions made opaque proxies of them: those are not looked at again.
    let extension = source.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if ["mov", "gif"].iter().any(|e| extension.eq_ignore_ascii_case(e)) {
        key.push(1);
    }
    // Those of AVI were also a picture or two late.
    if extension.eq_ignore_ascii_case("avi") {
        key.push(2);
    }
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

/// The largest size of the shape of `picture` that lies within `room`.
fn fit(picture: egui::Vec2, room: egui::Vec2) -> egui::Vec2 {
    picture * (room.x / picture.x).min(room.y / picture.y)
}

/// What can be typed about a file.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Bin,
    Tags,
}

impl Field {
    fn saved(self, m: &Media) -> String {
        match self {
            Field::Bin => m.bin.clone(),
            Field::Tags => m.tags.join(", "),
        }
    }
}

/// The text in a field that is being typed in.
pub(crate) struct Typed {
    media: u32,
    field: Field,
    text: String,
    widget: egui::Id,
}

enum Click {
    Append(u32),
    Overlay(u32),
    Proxy(u32),
    Relink(u32),
    Remove(u32),
    Source(u32),
    /// Picks one file, or with true adds it to the picked ones or takes it out.
    Pick(u32, bool),
    AppendPicked,
    RemovePicked,
    RemoveUnused,
    Unpick,
}

impl App {
    /// Adds files to the media list so they can be reviewed before editing.
    pub fn import(&mut self, paths: Vec<PathBuf>) {
        let (mut new, mut moved, mut errors) = (Vec::new(), Vec::new(), Vec::new());
        for path in paths {
            let path = stored_path(path);
            // A file rendered again under the same name is read again.
            let known = self.editor.project().media.iter().find(|m| m.path == path);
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
                    moved.push((id, path));
                }
                Ok(info) => new.push((path, info)),
                Err(e) => errors.push(format!("{e:#}")),
            }
        }
        self.editor.edit(|p| {
            for (path, info) in new {
                p.add_media(path, info.duration, info.video, info.audio_streams);
            }
        });
        // Each relink is its own step: it can be refused.
        for (id, path) in moved {
            self.relink(id, path);
        }
        match errors.as_slice() {
            [] => {}
            [e] => self.fail(format!("가져오기 실패: {e}")),
            [first, ..] => self.fail(format!("가져오기 실패 {}개: {first}", errors.len())),
        }
    }

    /// A file may have changed under its name: everything read from it is read again.
    fn forget(&mut self, media: u32) {
        self.pause();
        self.library.analyzed.remove(&media);
        self.drop_analysis(media);
        self.preview.reopen();
        self.close_angles();
        self.requested = None;
    }

    fn drop_analysis(&mut self, media: u32) {
        self.library.thumbnails.remove(&media);
        self.library.peaks.retain(|key, _| key.0 != media);
        self.silences = None;
    }

    /// The other missing files that have one of their name in `dir`. None that the project has already: two missing
    /// files of one name would become the same one.
    fn missing_found_in(&self, dir: &Path, picked: &Path) -> Vec<(u32, PathBuf, one_media::Info)> {
        let media = &self.editor.project().media;
        let mut taken: Vec<PathBuf> = media.iter().map(|m| m.path.clone()).collect();
        taken.push(picked.to_owned());
        let mut found = Vec::new();
        for m in media.iter().filter(|m| self.library.gone.has(m)) {
            let Some(path) = one_core::plain_name(&m.path).map(|name| dir.join(name)) else {
                continue;
            };
            if !taken.contains(&path)
                && path.is_file()
                && let Ok(info) = one_media::probe(&path)
            {
                taken.push(path.clone());
                found.push((m.id, path, info));
            }
        }
        found
    }

    /// Points a file of the list at `path`, and the other missing ones at those of their name beside it.
    fn relink(&mut self, media: u32, path: PathBuf) {
        fn point(p: &mut Project, (id, path, info): &(u32, PathBuf, one_media::Info)) -> anyhow::Result<()> {
            p.relink(*id, path.clone(), info.duration, info.video.clone(), info.audio_streams)
        }
        let path = stored_path(path);
        let result = one_media::probe(&path).and_then(|info| {
            let first = (media, path.clone(), info);
            // Clips outside an open sequence must be able to use the new files too.
            let mut root = self.editor.root();
            point(&mut root, &first)?;
            let mut files = path.parent().map_or_default(|dir| self.missing_found_in(dir, &path));
            files.retain(|file| file.0 != media && point(&mut root, file).is_ok());
            self.pause();
            let mut result = Ok(());
            self.editor.edit(|p| {
                result = point(p, &first);
                if result.is_ok() {
                    files.retain(|file| point(p, file).is_ok());
                }
            });
            result.map(|()| files)
        });
        match result {
            Ok(others) => {
                self.forget(media);
                for (id, ..) in &others {
                    self.forget(*id);
                }
                self.message = match others.len() {
                    0 => format!("다시 연결: {}", path.display()),
                    n => format!("다시 연결: {} 외 {n}개", path.display()),
                };
            }
            Err(e) => self.fail(format!("다시 연결 실패: {e:#}")),
        }
    }

    /// Which media the preview shows through a proxy.
    pub fn refresh_proxies(&mut self) {
        let found = self.editor.project().media.iter().filter_map(|m| {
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

    /// A large video gets a proxy by itself while proxies are shown.
    fn auto_proxy(&mut self, ctx: &egui::Context, m: &Media) {
        if self.proxy.on
            && !m.is_still()
            && m.video.as_ref().is_some_and(|v| v.width.max(v.height) >= 1920)
            && m.path.exists()
            && proxy_path(&self.data, &m.path).is_some_and(|p| !p.exists())
        {
            self.make_proxy(ctx, m.id);
        }
    }

    /// The proxy view was switched.
    pub(crate) fn switch_proxies(&mut self, ctx: &egui::Context) {
        let media = self.editor.project().media.clone();
        for m in &media {
            if m.generated.is_none() {
                self.auto_proxy(ctx, m);
            }
        }
        self.refresh_proxies();
    }

    pub(crate) fn make_proxy(&mut self, ctx: &egui::Context, media: u32) {
        let Some(source) = self.editor.project().media(media).map(|m| m.path.clone()) else {
            return;
        };
        let Some(target) = proxy_path(&self.data, &source) else {
            return;
        };
        if !self.proxy.making.insert((media, source.clone())) {
            return;
        }
        let (jobs, ctx, errors) = (self.jobs.0.clone(), ctx.clone(), self.errors.clone());
        // After the thumbnails, which are waited for: both at once hold two decoders, 500 MB each for 10-bit 4K.
        self.workers.proxying.push_after(&self.workers.pictures, move |ended| {
            let result = crate::job::caught(|| {
                std::fs::create_dir_all(target.parent().unwrap())
                    .map_err(anyhow::Error::from)
                    .and_then(|()| one_media::make_proxy(&source, &target, |_| !ended.load(Relaxed)))
                    .map_err(|e| format!("{e:#}"))
            })
            .flatten();
            let note = match result {
                Ok(Some(why)) => Some(format!("프록시를 CPU로 생성 (GPU 인코더 실패: {why})")),
                Ok(None) => (!target.exists()).then(|| "투명한 부분이 있는 영상은 프록시를 만들지 않습니다".to_owned()),
                Err(e) => {
                    if !ended.load(Relaxed) {
                        *errors.locked() = Some(format!("프록시 생성 실패: {e}"));
                    }
                    None
                }
            };
            let _ = jobs.send(Finished::Proxy(media, source, note));
            ctx.request_repaint();
        });
    }

    /// Drops the background work that has not started and stops what runs. A decoder or encoder is waited for at exit.
    pub(crate) fn end_lines(&mut self) {
        let ended = [&mut self.workers.pictures, &mut self.workers.proxying].map(|line| std::mem::take(line).end());
        for thread in ended {
            self.workers.keep(thread);
        }
        // Sound only, no video decoder: may outlive the window.
        std::mem::take(&mut self.workers.waves).end();
    }

    /// What was read from files no longer in the project (taken off the list, an import undone) is given back,
    /// and what is still on its way for them is not kept. An undo that brings one back has it read again.
    fn forget_removed(&mut self) {
        let media = &self.editor.project().media;
        // On most frames every file read is in the list being edited, and the whole project is not looked at.
        if self.library.analyzed.keys().all(|&id| media.iter().any(|m| m.id == id)) {
            return;
        }
        let kept = self.editor.media_ids();
        let gone: Vec<u32> = (self.library.analyzed.keys())
            .filter(|id| !kept.contains(id))
            .copied()
            .collect();
        for id in gone {
            self.library.analyzed.remove(&id);
            self.drop_analysis(id);
        }
    }

    /// Thumbnails and waveforms are made in the background, once per file.
    pub fn analyze(&mut self, ctx: &egui::Context) {
        self.forget_removed();
        self.library.gone.look(&self.editor.project().media, ctx);
        let mut new = false;
        // A missing file is looked for again and again, and analysed once it is there (a drive plugged in).
        let changed: Vec<Media> = self
            .editor
            .project()
            .media
            .iter()
            .filter(|m| {
                m.generated.is_none()
                    && self
                        .library
                        .analyzed
                        .get(&m.id)
                        .is_none_or(|a| a.path != m.path || a.missing && !self.library.gone.has(m))
            })
            .cloned()
            .collect();
        let mut missed = Vec::new();
        for m in changed {
            // The id had another file before: after a relink, or an undo and a new import.
            self.drop_analysis(m.id);
            self.library.analyses += 1;
            let run = self.library.analyses;
            let missing = !m.path.exists();
            self.library.gone.set(m.path.clone(), missing);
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
                missed.push(m.path.display().to_string());
                *errors.locked() = Some(match &missed[..] {
                    [one] => format!("파일이 없습니다: {one}"),
                    [first, ..] => format!("파일 {}개가 없습니다: {first} 등", missed.len()),
                    [] => unreachable!(),
                });
                continue;
            }
            if m.video.is_some() {
                let (path, id, jobs, ctx) = (m.path.clone(), m.id, jobs.clone(), ctx.clone());
                let times = strip_times(m.duration);
                self.workers.pictures.push(move |ended| {
                    // Media with unreadable frames remains available for editing without thumbnails.
                    let _ = one_media::thumbnails(&path, &times, |w, h, rgb| {
                        let image = egui::ColorImage::from_rgb([w as usize, h as usize], &rgb);
                        let _ = jobs.send(Finished::Thumbnail(id, run, image));
                        ctx.request_repaint();
                        !ended.load(Relaxed)
                    });
                });
                self.auto_proxy(&self.ctx.clone(), &m);
            }
            self.workers.waves.push(move |ended| {
                for stream in 0..m.audio_streams {
                    if ended.load(Relaxed) {
                        return;
                    }
                    // Without one for a stream that cannot be read, what asks for it would wait for ever.
                    let peaks = one_media::peaks(&m.path, (stream, m.audio_streams)).unwrap_or_default();
                    let _ = jobs.send(Finished::Peaks(m.id, run, stream, peaks));
                    ctx.request_repaint();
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
                Finished::Saved(path, Ok(())) => self.message = format!("저장: {}", path.display()),
                Finished::Saved(_, Err(e)) => self.fail(format!("저장 실패: {e}")),
                Finished::Proxy(media, source, note) => {
                    self.proxy.making.remove(&(media, source));
                    if let Some(why) = note {
                        self.message = why;
                    }
                    new = true;
                }
            }
        }
        if new {
            self.refresh_proxies();
        }
    }

    /// The files the delete keys and the panel's buttons work on. A selection on the timeline comes first.
    pub(crate) fn picked_media(&self) -> Vec<u32> {
        if !self.view.media || !self.timeline.selected.is_empty() || self.timeline.cue.is_some() {
            return Vec::new();
        }
        let listed = self.editor.project().media.iter().map(|m| m.id);
        listed.filter(|id| self.library.selected.contains(id)).collect()
    }

    /// Takes files off the list as one undo step. The ones on the timeline stay.
    pub(crate) fn remove_files(&mut self, ids: &[u32]) {
        let mut gone = 0;
        self.editor
            .edit(|p| gone = ids.iter().filter(|&&id| p.remove_media(id)).count());
        self.library.selected.clear();
        self.message = match ids.len() - gone {
            0 => format!("미디어 {gone}개 제거"),
            used => format!("미디어 {gone}개 제거, {used}개는 타임라인에서 사용 중"),
        };
    }

    fn unused_media(&self) -> Vec<u32> {
        let p = self.editor.project();
        let files = p.media.iter().filter(|m| m.generated.is_none());
        files.map(|m| m.id).filter(|&id| !p.media_in_use(id)).collect()
    }

    fn media_entry(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        // No box round a file that is not picked: the pictures and the space between them part the list.
        let mut frame = egui::Frame::group(ui.style()).stroke(egui::Stroke::new(1.0, Color32::TRANSPARENT));
        let accent = crate::chrome::ACCENT.of(ui.ctx());
        if self.library.selected.contains(&m.id) {
            frame = frame
                .stroke(egui::Stroke::new(2.0, accent))
                .fill(accent.gamma_multiply(0.12));
        } else if self.source.as_ref().is_some_and(|source| source.media == m.id) {
            frame = frame.stroke(egui::Stroke::new(1.0, accent));
        }
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Drag the picture or the name onto the timeline to lay it there (see `Timeline::take_drop`).
            // Not the whole card: a hand that moves while clicking a button would drag instead.
            // A file that is gone cannot be laid on the timeline.
            let gone = self.library.gone.has(m);
            let face = if !gone {
                let source = ui.scope_id().with(("media", m.id));
                // One of several picked files takes the others along, whatever is selected on the timeline.
                let ids: Vec<u32> = if self.library.selected.contains(&m.id) {
                    let media = self.editor.project().media.iter();
                    let picked = media.filter(|m| self.library.selected.contains(&m.id) && !self.library.gone.has(m));
                    picked.map(|m| m.id).collect()
                } else {
                    vec![m.id]
                };
                let face = ui.dnd_drag_source(source, ids, |ui| self.media_face(ui, m));
                face.response
                    .interact(egui::Sense::click())
                    .on_hover_text("더블클릭: 원본 보기 · Ctrl+클릭: 여러 개 선택")
            } else {
                let face = ui.scope(|ui| self.media_face(ui, m));
                face.response.interact(egui::Sense::click())
            };
            if face.double_clicked() && !gone && !m.is_still() {
                *click = Some(Click::Source(m.id));
            } else if face.clicked() {
                *click = Some(Click::Pick(m.id, ui.input(|i| i.modifiers.command)));
            } else if face.secondary_clicked() && !self.library.selected.contains(&m.id) {
                *click = Some(Click::Pick(m.id, false));
            }
            face.context_menu(|ui| self.media_menu(ui, m, click));
            if !m.tags.is_empty() {
                ui.add(egui::Label::new(m.tags.join(", ")).wrap());
            }
            // Only the picked file shows its buttons, so that many files fit. A missing one asks to be found.
            if self.library.selected.contains(&m.id) || gone {
                self.media_buttons(ui, m, click);
            }
        });
    }

    /// The right-click menu of a file, or of all the picked ones when it is one of them.
    fn media_menu(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        let count = self.library.selected.len();
        let many = count > 1 && self.library.selected.contains(&m.id);
        let mut entry = |ui: &mut egui::Ui, text: &str, what: Click| {
            if ui.button(text).clicked() {
                *click = Some(what);
                ui.close();
            }
        };
        if many {
            entry(ui, &format!("{count}개 타임라인에 추가"), Click::AppendPicked);
            entry(ui, &format!("{count}개 제거"), Click::RemovePicked);
            return;
        }
        if !self.library.gone.has(m) {
            entry(ui, "타임라인에 추가", Click::Append(m.id));
            entry(ui, "재생 위치에 겹치기", Click::Overlay(m.id));
            if !m.is_still() {
                entry(ui, "원본 보기", Click::Source(m.id));
            }
        } else {
            entry(ui, "다시 연결", Click::Relink(m.id));
        }
        ui.separator();
        entry(ui, "제거", Click::RemovePicked);
    }

    /// The picture, name and length of a file.
    fn media_face(&self, ui: &mut egui::Ui, m: &Media) {
        ui.horizontal(|ui| {
            // The whole row takes the click, not only the words.
            ui.set_min_width(ui.available_width());
            // The place is kept without a picture (sound only, or not made yet), so that no name jumps.
            let (slot, _) = ui.allocate_exact_size(egui::vec2(64.0, 36.0), egui::Sense::hover());
            if let Some(t) = self.library.thumbnails.get(&m.id).and_then(|s| s.first()) {
                egui::Image::new(t).corner_radius(4).paint_at(
                    ui,
                    egui::Rect::from_center_size(slot.center(), fit(t.resolution_vec2(), slot.size())),
                );
            } else {
                ui.painter().rect_filled(slot, 4.0, crate::chrome::WELL.of(ui.ctx()));
            }
            let name = m.path.file_name().unwrap_or_default().to_string_lossy();
            let seconds = m.duration / SECOND;
            ui.vertical(|ui| {
                // Not selectable: a press on the name is the start of a drag.
                ui.add(egui::Label::new(name).truncate().selectable(false))
                    .on_hover_text(m.path.display().to_string());
                let length = if m.is_still() {
                    "이미지".to_owned()
                } else {
                    crate::chrome::min_sec(seconds)
                };
                crate::chrome::digits(ui, &length, 12.0, ui.visuals().weak_text_color());
            });
        });
    }

    fn media_buttons(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        if self.library.gone.has(m) {
            ui.colored_label(crate::chrome::DANGER.of(ui.ctx()), "파일 없음");
            if ui.button("다시 연결").clicked() {
                *click = Some(Click::Relink(m.id));
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            // A file with sound only has no track above to lay over: it goes at the playhead.
            let (append, overlay) = if m.video.is_some() {
                (
                    ("타임라인에 추가", "타임라인 끝에 붙이기"),
                    ("위에 겹치기", "재생 위치의 위 트랙에 추가"),
                )
            } else {
                (
                    ("끝에 붙이기", "소리 트랙의 끝에 붙이기"),
                    // Not "넣기": the source view's 넣기 pushes what follows, this lays over it.
                    ("재생 위치에 겹치기", "빈 소리 트랙에 추가. 뒤 클립은 밀리지 않음"),
                )
            };
            if ui.button(append.0).on_hover_text(append.1).clicked() {
                *click = Some(Click::Append(m.id));
            }
            if ui.button(overlay.0).on_hover_text(overlay.1).clicked() {
                *click = Some(Click::Overlay(m.id));
            }
            if !m.is_still() && ui.button("원본 보기").on_hover_text("구간 선택해서 넣기").clicked() {
                *click = Some(Click::Source(m.id));
            }
            if self.proxy.making.contains(&(m.id, m.path.clone())) {
                ui.spinner();
            }
        });
        egui::CollapsingHeader::new("더 보기")
            .id_salt(("more", m.id))
            .show(ui, |ui| self.media_more(ui, m, click))
            .header_response
            .on_hover_text("프록시, 폴더, 태그, 목록에서 제거");
    }

    /// The proxy and the folder of a file, which are not needed often.
    fn media_more(&self, ui: &mut egui::Ui, m: &Media, click: &mut Option<Click>) {
        if m.video.is_none() || m.is_still() || self.proxy.making.contains(&(m.id, m.path.clone())) {
        } else if proxy_path(&self.data, &m.path).is_some_and(|p| p.exists()) {
            ui.weak("프록시 있음");
        } else if ui
            .button("프록시 만들기")
            .on_hover_text("탐색이 느릴 때 쓰는 저해상도 사본")
            .clicked()
        {
            *click = Some(Click::Proxy(m.id));
        }
        self.typed_field(ui, m, Field::Bin);
        self.typed_field(ui, m, Field::Tags).on_hover_text("쉼표로 구분하세요");
        let used = self.editor.project().media_in_use(m.id);
        if ui
            .add_enabled(!used, egui::Button::new("목록에서 제거"))
            .on_disabled_hover_text("타임라인에서 사용 중")
            .clicked()
        {
            *click = Some(Click::Remove(m.id));
        }
    }

    /// What is typed is kept aside until the field is left, so that the entry does not jump while typing. It is not
    /// taken from the field here: the field may be gone in the frame it is left (see `keep_typed`).
    fn typed_field(&self, ui: &mut egui::Ui, m: &Media, field: Field) -> egui::Response {
        let mut typed = self.library.typed.borrow_mut();
        let kept = typed.iter().position(|t| (t.media, t.field) == (m.id, field));
        let mut text = kept.map_or_else(|| field.saved(m), |i| typed[i].text.clone());
        let hint = match field {
            Field::Bin => "폴더",
            Field::Tags => "태그",
        };
        // Its own id, or the field loses the focus when tags appear above it.
        let id = ui.scope_id().with((hint, m.id));
        let response = ui.add(egui::TextEdit::singleline(&mut text).id(id).hint_text(hint));
        // Only what the user changed: an untouched field must not put its old text back over an undo.
        if response.changed() {
            typed.retain(|t| (t.media, t.field) != (m.id, field));
            typed.push(Typed {
                media: m.id,
                field,
                text,
                widget: response.id,
            });
        }
        response
    }

    /// Puts a typed folder or tags into the project once the field is left, whatever was clicked to leave it.
    fn keep_typed(&mut self, ctx: &egui::Context) {
        // The entry moves when it gets a folder or tags: not between a press and its release.
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let focused = ctx.memory(|memory| memory.focused());
        let typed = self.library.typed.get_mut();
        let left: Vec<Typed> = typed.extract_if(.., |t| Some(t.widget) != focused).collect();
        for t in left {
            let media = self.editor.project().media(t.media);
            if media.is_none_or(|m| t.field.saved(m) == t.text) {
                continue;
            }
            self.editor.edit(|p| match t.field {
                Field::Bin => p.set_bin(t.media, &t.text),
                Field::Tags => p.set_media_tags(t.media, &t.text),
            });
        }
    }

    pub fn media_list(&mut self, ui: &mut egui::Ui) {
        let dropping =
            ui.input(|i| !i.raw.hovered_files.is_empty()) && self.next_step() != Some(crate::view::NextStep::Import);
        ui.horizontal_wrapped(|ui| {
            ui.heading(if dropping { "미디어에 놓기" } else { "미디어" });
            if ui.button("가져오기").on_hover_text("미디어 가져오기").clicked() {
                self.import_dialog();
            }
        });
        // Or the panel shrinks to its heading while there is nothing in it.
        ui.take_available_width();
        if self.editor.project().media.is_empty() {
            ui.weak("가져온 파일 없음");
        }
        // Searching and sorting are for a list too long to take in at once, and stay while they are in use.
        let many = self.editor.project().media.len() > 4;
        if many || !self.library.search.is_empty() {
            ui.add(egui::TextEdit::singleline(&mut self.library.search).hint_text("이름 검색"));
        }
        if !self.library.tag_filter.is_empty() || self.editor.project().media.iter().any(|m| !m.tags.is_empty()) {
            ui.add(egui::TextEdit::singleline(&mut self.library.tag_filter).hint_text("태그로 필터"));
        }
        if many || self.library.order != Order::Added {
            egui::ComboBox::from_id_salt("media-order")
                .selected_text(self.library.order.label())
                .show_ui(ui, |ui| {
                    for order in Order::ALL {
                        ui.selectable_value(&mut self.library.order, order, order.label());
                    }
                });
        }
        let mut click = None;
        // Picking on the timeline drops the pick here, so that the delete keys have one target.
        if !self.timeline.selected.is_empty() || self.timeline.cue.is_some() {
            self.library.selected.clear();
        }
        let picked = self.picked_media().len();
        if picked > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{picked}개 선택"));
                for (text, what) in [
                    ("추가", Click::AppendPicked),
                    ("제거", Click::RemovePicked),
                    ("해제", Click::Unpick),
                ] {
                    if ui.button(text).clicked() {
                        click = Some(what);
                    }
                }
            });
        }
        // Asked every frame: it stops at the first file nobody uses instead of listing them all.
        let p = self.editor.project();
        let any_unused = || (p.media.iter().filter(|m| m.generated.is_none())).any(|m| !p.media_in_use(m.id));
        let unused = picked <= 1 && p.duration() > 0 && any_unused();
        let mut open_bin = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut bins: BTreeMap<&str, Vec<&Media>> = BTreeMap::new();
            let tag = self.library.tag_filter.trim().to_lowercase();
            for m in self.editor.project().search_media(&self.library.search) {
                if !tag.is_empty() && !m.tags.iter().any(|label| label.to_lowercase().contains(&tag)) {
                    continue;
                }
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
                    egui::CollapsingHeader::new(bin).default_open(true).show(ui, |ui| {
                        if ui.button("별도 창으로 열기").clicked() {
                            open_bin = Some(bin.to_owned());
                        }
                        entries(ui);
                    });
                }
            }
            // Under the files: it is for tidying up now and then.
            if unused && ui.button("안 쓰는 파일 제거").clicked() {
                click = Some(Click::RemoveUnused);
            }
        });
        if let Some(bin) = open_bin {
            self.library.open_bins.insert(bin);
        }
        let mut closed = Vec::new();
        for bin in &self.library.open_bins {
            let mut media: Vec<_> = self.editor.project().media.iter().filter(|m| &m.bin == bin).collect();
            self.library.order.sort(&mut media);
            let mut open = !media.is_empty();
            if open {
                egui::Window::new(bin)
                    .id(egui::Id::unique(("media-bin", bin)))
                    .open(&mut open)
                    .vscroll(true)
                    .default_width(300.0)
                    .show(ui.ctx(), |ui| {
                        for m in media {
                            self.media_entry(ui, m, &mut click);
                        }
                    });
            }
            if !open {
                closed.push(bin.clone());
            }
        }
        for bin in closed {
            self.library.open_bins.remove(&bin);
        }
        self.keep_typed(ui.ctx());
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
                self.ask_file(|dialog| dialog.pick_file(), move |app, path| app.relink(id, path));
            }
            Some(Click::Remove(id)) => self.editor.edit(|p| {
                p.remove_media(id);
            }),
            Some(Click::Source(id)) => self.open_source(id),
            Some(Click::Pick(id, more)) => {
                self.timeline.selected.clear();
                self.timeline.cue = None;
                if !more {
                    self.library.selected.clear();
                    self.library.selected.insert(id);
                } else if !self.library.selected.remove(&id) {
                    self.library.selected.insert(id);
                }
            }
            Some(Click::AppendPicked) => {
                let ids = self.picked_media();
                self.editor.edit(|p| {
                    for id in ids {
                        p.append(id);
                    }
                });
            }
            Some(Click::RemovePicked) => self.remove_files(&self.picked_media()),
            Some(Click::RemoveUnused) => self.remove_files(&self.unused_media()),
            Some(Click::Unpick) => self.library.selected.clear(),
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "tests/media_panel.rs"]
mod tests;
