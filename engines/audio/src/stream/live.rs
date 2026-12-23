//! 会话和一条实时服务连接之间的接口。连接只管收发和翻译协议；切句、排序、断句、记账都在会话那边。

use crate::{Error, backend::Utterance};

/// 都不阻塞。`Err` 之后这条连接不再能用，只剩 [`Live::close`]。
pub(crate) trait Live {
    /// 交一块 16 kHz 音频。`true` 是收下了（哪怕还没写到网络上），绝不能再交一次；`false` 是一个样本都没收。
    fn send(&mut self, pcm: &[i16]) -> Result<bool, Fault>;

    /// 上次提交以来的音频是一片，要它的结果。只有 OpenAI 用；第几次提交从 0 数。
    fn commit(&mut self) -> Result<bool, Fault>;

    /// 不再有音频了，叫服务把剩下的吐完。OpenAI 没有这种指令，什么都不做。
    fn finish(&mut self) -> Result<bool, Fault>;

    /// 续写没写完的、读一条消息。写堵着的时候也照样读。
    fn poll(&mut self) -> Result<Option<Message>, Fault>;

    /// 断开；不等、不报错、调几次都行。
    fn close(&mut self);

    /// 模拟的，不记账。
    fn is_simulated(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Message {
    /// 还没定的文字，到现在的全文。`start_ms` 从会话第一帧算；`commit` 是它属于哪次提交（OpenAI）。
    Draft {
        start_ms: Option<u64>,
        commit: Option<u64>,
        text: String,
    },
    /// 百炼定了的一句，时间从会话第一帧算；空文字的不交。
    Sentence(Utterance),
    /// OpenAI 第 `commit` 次提交的结果，先后不保证；`text` 是 `None` 时服务没认出来。
    Piece {
        commit: u64,
        text: Option<String>,
        language: Option<String>,
        seconds: Option<f64>,
    },
    /// 到现在一共用了多少（百炼）。
    Used(Used),
    /// 服务说全部做完了（百炼）。
    Done,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Used {
    pub seconds: f64,
    /// 服务没报时是 `None`。
    pub tokens: Option<[u64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Disconnected,
    /// 服务明说的错：Key 不对、额度、参数。
    Failed(Error),
}
