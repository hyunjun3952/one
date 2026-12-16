//! A decoder that works one picture ahead of whoever reads it. An export reads a file in order, and what it
//! does with one picture (putting it on the canvas, scaling it down) goes on while the next is being decoded
//! and copied off the GPU.
use crate::video::Reader;
use crate::{Cursor, Frame};
use anyhow::{Context as _, Result, anyhow};
use one_core::{SECOND, Time};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

/// A picture, the time from which the one after it shows, and whether it was ready before it was asked for.
type Answer = Result<(Arc<Frame>, Time, bool)>;

/// Answers as the `Cursor` it holds would, whatever the times and their order: a guess about the next time
/// only decides what is decoded in advance, and an answer is used only if it is the right one.
pub struct Ahead {
    wants: Option<Sender<Time>>,
    answers: Receiver<Answer>,
    thread: Option<JoinHandle<()>>,
    /// The picture last given, and the time from which the one after it shows.
    held: Option<(Arc<Frame>, Time)>,
    /// How many asks were answered by a picture decoded before them.
    pub(crate) hits: u32,
    /// How many asks were answered by the picture already in hand, without asking the decoder.
    pub(crate) kept: u32,
}

impl Ahead {
    pub fn new(cursor: Cursor) -> Self {
        let (wants, asked) = channel();
        let (answered, answers) = channel();
        Self {
            wants: Some(wants),
            answers,
            thread: Some(std::thread::spawn(move || work(cursor, asked, answered))),
            held: None,
            hits: 0,
            kept: 0,
        }
    }
}

/// Answers each time asked, then decodes for the one that the pace of the asking points to.
fn work(mut cursor: Cursor, asked: Receiver<Time>, answered: Sender<Answer>) {
    let mut last: Option<Time> = None;
    let mut ready: Option<(Arc<Frame>, Time)> = None;
    while let Ok(t) = asked.recv() {
        // Used only where it is the picture for `t`, wherever the guess was.
        let early = ready.take().filter(|(frame, until)| frame.pts <= t && t < *until);
        let answer = match early {
            Some((frame, until)) => Ok((frame, until, true)),
            None => cursor.frame_span(t).map(|(frame, until)| (frame, until, false)),
        };
        if answered.send(answer).is_err() {
            break;
        }
        // The next ask is as far on as this one was from the one before. A jump has no pace to follow.
        if let Some(step) = last
            .map(|before| t - before)
            .filter(|step| *step != 0 && step.abs() <= SECOND)
            && t + step >= 0
        {
            ready = cursor.frame_span(t + step).ok();
        }
        last = Some(t);
    }
}

impl Reader for Ahead {
    fn is_near(&self, t: Time) -> bool {
        self.held
            .as_ref()
            .is_some_and(|(frame, until)| t >= frame.pts && t < until.saturating_add(2 * SECOND))
    }

    fn position(&self) -> Time {
        self.held.as_ref().map_or(0, |(frame, _)| frame.pts)
    }

    fn frame_at(&mut self, t: Time) -> Result<Arc<Frame>> {
        if let Some((frame, until)) = &self.held
            && frame.pts <= t
            && t < *until
        {
            self.kept += 1;
            return Ok(frame.clone());
        }
        let stopped = || anyhow!("the decoder thread stopped");
        let wants = self.wants.as_ref().context("the decoder was closed")?;
        wants.send(t).map_err(|_| stopped())?;
        let (frame, until, early) = self.answers.recv().map_err(|_| stopped())??;
        self.hits += u32::from(early);
        self.held = Some((frame.clone(), until));
        Ok(frame)
    }
}

impl Drop for Ahead {
    /// A decoder holds the file and video memory, and one still being torn down when the process exits crashes
    /// it: the thread is waited for.
    fn drop(&mut self) {
        self.wants = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "tests/ahead.rs"]
mod tests;
