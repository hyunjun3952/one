//! The timeline's pictures, decoded and put together one output frame at a time.
use crate::ahead::Ahead;
use crate::render::lettering;
use crate::video::pooled;
use crate::{Canvas, Colour, Cursor, Item, Renderer, Subtitles};
use anyhow::{Result, bail};
use ffmpeg_next::frame;
use one_core::{Blend, Project, Transform};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The decoders of the timeline's pictures.
#[derive(Default)]
pub(crate) struct Picture {
    cursors: Vec<(PathBuf, Ahead)>,
    subtitles: Subtitles,
    renderer: Renderer,
    /// Pictures come out with their opacity, in YUVA420P, and not over black.
    pub(super) transparent: bool,
    /// Files opened so far.
    pub(super) opened: u32,
}

impl Picture {
    /// What shows at output frame `n`, bottom first.
    pub(super) fn items(&mut self, project: &Project, n: i64) -> Result<Vec<Item>> {
        let mut taken = 0;
        let cursors = &mut self.cursors;
        let opened = &mut self.opened;
        let items = self
            .renderer
            .items(project, project.rate.frame_time(n), &mut |_, media, source| {
                let open = |path: &Path| {
                    *opened += 1;
                    Cursor::open(path).map(Ahead::new)
                };
                let frame = pooled(cursors, media.path.clone(), open, source, taken)?;
                taken += 1;
                Ok(Some(frame))
            })?;
        // A decoder holds video memory: keep only those of the clips showing.
        self.cursors.drain(..self.cursors.len() - taken);
        // An export that silently lacks an effect would look finished and is not.
        if let Some(problem) = self.renderer.problems.pop() {
            bail!("{problem}");
        }
        Ok(items)
    }

    /// Matrix and range of the output: those of the bottom picture at frame `n`.
    pub(crate) fn colour(&mut self, project: &Project, n: i64) -> Result<Colour> {
        Ok(crate::colours(&self.items(project, n)?, project.size.1))
    }

    pub(crate) fn at(&mut self, project: &Project, n: i64, canvas: &mut Canvas) -> Result<frame::Video> {
        let mut items = self.items(project, n)?;
        let (now, size) = (project.rate.frame_time(n), canvas.size());
        let words = match project.subtitle_at(now) {
            Some(cue) => {
                let word = cue.word_at(now - cue.start);
                self.subtitles
                    .bitmap_at(&cue.text, &cue.styled(&project.style), size, Some(word))?
            }
            None => None,
        };
        if self.transparent {
            // One more picture on top: its opacity counts too.
            if let Some(bitmap) = words {
                items.push(Item::Picture {
                    frame: Arc::new(lettering(Some(&bitmap), size)?),
                    transform: Transform::default(),
                    opacity: 1.0,
                    blend: Blend::Normal,
                });
            }
            return self.renderer.compose_clear(canvas, &items);
        }
        let mut out = self.renderer.compose(canvas, &items)?;
        if let Some(bitmap) = words {
            canvas.overlay(&mut out, &bitmap)?;
        }
        Ok(out)
    }
}
