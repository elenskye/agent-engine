//! 分片 PCM 压成 M4A 及 multipart/form-data 拼装。

use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use engine_core::{
    Cancel,
    call::{TempFileBuilder, Zeroizing},
};

use crate::{
    Error,
    decode::{self, Format},
    pcm::Memory,
    time::Origin,
};

use super::{CloudError, Failure, Kind};

static BOUNDARY_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct EncodedPiece {
    pub bytes: Vec<u8>,
    pub delay_ms: u64,
    pub duration_ms: u64,
}

pub(crate) fn encode_piece_m4a(
    transport: &dyn super::transport::Transport,
    pcm: &[i16],
    max_bytes: usize,
    cancel: &Cancel,
) -> Result<EncodedPiece, Failure> {
    if cancel.is_cancelled() {
        return Err(Failure::NotAccepted {
            error: CloudError::new(Kind::Cancelled, "已取消"),
            retry_after: None,
            sent: false,
            again: false,
        });
    }
    if pcm.is_empty() {
        return Err(Failure::NotAccepted {
            error: CloudError::new(Kind::BadAudio, "音频片段为空"),
            retry_after: None,
            sent: false,
            again: false,
        });
    }

    let mut builder = TempFileBuilder::new();
    builder.prefix("engine-audio-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|_| Failure::NotAccepted {
        error: CloudError::new(Kind::Service, "创建临时目录失败"),
        retry_after: None,
        sent: false,
        again: false,
    })?;
    let path = dir.path().join("piece.m4a");
    let mut mem = Memory::new(pcm, Origin::ZERO);
    let exported = export_m4a(transport, &mut mem, 0..pcm.len() as u64, &path, cancel)
        .map_err(map_encode_error)?;
    let bytes = fs::read(&path).map_err(|_| Failure::NotAccepted {
        error: CloudError::new(Kind::Service, "读取编码后的音频失败"),
        retry_after: None,
        sent: false,
        again: false,
    })?;
    if bytes.len() > max_bytes {
        return Err(Failure::NotAccepted {
            error: CloudError::new(Kind::TooLarge, "编码后的音频超过单次上传上限"),
            retry_after: None,
            sent: false,
            again: false,
        });
    }
    Ok(EncodedPiece {
        bytes,
        delay_ms: Origin::ZERO.ms(exported.delay),
        duration_ms: Origin::ZERO.ms(pcm.len() as u64),
    })
}

fn map_encode_error(err: Error) -> Failure {
    let (kind, detail) = match err {
        Error::Cancelled => (Kind::Cancelled, "已取消"),
        Error::Unsupported(_) => (Kind::Service, "当前平台不支持编码音频"),
        Error::TooLarge(_) => (Kind::TooLarge, "音频片段超过上限"),
        Error::NotAudio(_) => (Kind::BadAudio, "音频片段无效"),
        _ => (Kind::Service, "音频编码失败"),
    };
    Failure::NotAccepted {
        error: CloudError::new(kind, detail),
        retry_after: None,
        sent: false,
        again: false,
    }
}

fn next_boundary() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = BOUNDARY_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("engine-audio-{}-{nanos}-{seq}", std::process::id())
}

/// 构造流式 multipart 的头部与尾部；头部可能含 OSS 临时签名，放进 `Zeroizing`。
pub(crate) fn multipart_head_tail(
    fields: &[(&str, &str)],
    filename: &str,
    mime: &str,
) -> Option<(String, Zeroizing<Vec<u8>>, Vec<u8>)> {
    if filename.contains(['"', '\\', '\r', '\n']) || mime.contains(['\r', '\n']) {
        return None;
    }
    let boundary = next_boundary();
    let mut head = Vec::new();
    for &(name, value) in fields {
        if name.contains(['"', '\\', '\r', '\n']) || value.contains(['\r', '\n']) {
            return None;
        }
        head.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    head.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    let tail = format!("\r\n--{boundary}--\r\n").into_bytes();
    Some((
        format!("multipart/form-data; boundary={boundary}"),
        Zeroizing::new(head),
        tail,
    ))
}

pub(crate) fn multipart_bytes(
    fields: &[(&str, &str)],
    filename: &str,
    mime: &str,
    file: &[u8],
) -> Option<(String, Zeroizing<Vec<u8>>)> {
    let (content_type, mut head, tail) = multipart_head_tail(fields, filename, mime)?;
    head.reserve(file.len() + tail.len());
    head.extend_from_slice(file);
    head.extend_from_slice(&tail);
    Some((content_type, head))
}

pub(crate) fn normalized_language(lang: Option<&str>) -> Option<&str> {
    lang.map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
}

pub(crate) fn export_m4a(
    _transport: &dyn super::transport::Transport,
    pcm: &mut dyn crate::pcm::Pcm,
    range: std::ops::Range<crate::time::Frame>,
    path: &std::path::Path,
    cancel: &Cancel,
) -> Result<decode::Exported, Error> {
    #[cfg(any(test, feature = "samples"))]
    if let Some(bytes) = _transport.fake_m4a(range.end - range.start) {
        if pcm.skip(range.end, cancel)? != range.end {
            return Err(Error::Changed);
        }
        fs::write(path, bytes)?;
        return Ok(decode::Exported {
            delay: 0,
            frames: range.end - range.start,
        });
    }
    decode::export(pcm, range, Format::M4a, path, cancel)
}
