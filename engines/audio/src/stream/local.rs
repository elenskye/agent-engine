//! 本机：收一片认一片，开着的那片隔一阵重认一遍出临时文字。

use std::time::Duration;

use super::{
    End, Lane, Mode, Output, Step, Stop, Time, Turn,
    split::{Limits, Slice, Splitter},
};
use crate::{
    Cancel, Error,
    backend::{Backend, Raw, Request},
    time::{FRAMES_PER_MS, Frame, RATE},
};

const REFRESH: Frame = 2000 * FRAMES_PER_MS;

pub(super) struct Local {
    backend: Box<dyn Backend>,
    splitter: Splitter,
    language: Option<String>,
    drafts: bool,
    time: Time,
    index: usize,
    /// 临时文字认到哪了；说到 `rest` 以前先歇着，跨片也算，占用才不过一成。
    drafted: Frame,
    rest: Frame,
}

impl Local {
    pub fn new(
        mut backend: Box<dyn Backend>,
        language: Option<String>,
        drafts: bool,
        time: Time,
    ) -> Result<Self, Error> {
        backend.prepare()?;
        let mut limits = Limits::DEFAULT;
        if let Some(max) = backend.identity().max_piece {
            limits.max = limits.max.min(max / FRAMES_PER_MS);
        }
        let mut local = Self {
            backend,
            splitter: Splitter::new(limits),
            language,
            drafts,
            time,
            index: 0,
            drafted: 0,
            rest: 0,
        };
        // 模型到第一次认才载入：先认一小段静音，免得第一句等它。
        local.recognize(&vec![0; RATE as usize / 2])?;
        Ok(local)
    }

    fn recognize(&mut self, pcm: &[i16]) -> Result<Raw, Error> {
        self.backend.transcribe(&Request {
            index: self.index,
            pcm,
            language: self.language.as_deref(),
            // 外面的取消只在两片之间看：片里取消，刚认出来的字就丢了。
            cancel: &Cancel::new(),
        })
    }

    fn settle(&mut self, slice: Slice, out: &mut Output) -> Result<(), Stop> {
        let raw = self.recognize(&slice.pcm);
        self.index += 1;
        self.drafted = 0;
        match raw {
            Ok(raw) => {
                out.settle(slice.piece, Some(raw));
                // 强切的那片还扣着最后一句，先当临时文字给。
                out.draft = self.drafts.then(|| out.preview(vec![]));
                Ok(())
            }
            Err(e) => {
                out.miss(slice.piece);
                Err(Stop::End(End::Failed(e)))
            }
        }
    }

    fn refresh(&mut self, out: &mut Output) {
        let Some((piece, pcm, spoken)) = self.splitter.draft() else {
            return;
        };
        let fresh = spoken.saturating_sub(self.drafted.max(piece.frames[0]));
        if fresh < REFRESH || spoken < self.rest {
            return;
        }
        let pcm = pcm.to_vec();
        let start = self.time.now();
        // 临时文字认不出来不要紧，收片时还要再认。
        if let Ok(raw) = self.recognize(&pcm) {
            out.draft = Some(out.preview(vec![(piece, raw)]));
        }
        let took = self.time.now().saturating_sub(start);
        self.drafted = spoken;
        self.rest = spoken + took.as_millis() as Frame * 10 * FRAMES_PER_MS;
    }
}

impl Lane for Local {
    fn queued(&self) -> usize {
        self.splitter.queued()
    }

    fn accept(&mut self, pcm: &[i16]) {
        self.splitter.push(pcm);
    }

    fn step(&mut self, turn: &Turn, out: &mut Output) -> Result<Step, Stop> {
        if turn.mode == Mode::Collect {
            return Ok(Step::Done);
        }
        let mut slice = self.splitter.next();
        if slice.is_none() && turn.mode == Mode::Flush {
            slice = self.splitter.finish();
            if slice.is_none() {
                return Ok(Step::Done);
            }
        }
        match slice {
            Some(slice) => self.settle(slice, out)?,
            None if self.drafts => self.refresh(out),
            None => {}
        }
        Ok(Step::Busy)
    }

    fn close(&mut self, _until: Duration, out: &mut Output) {
        while let Some(slice) = self.splitter.finish() {
            out.miss(slice.piece);
        }
    }
}
