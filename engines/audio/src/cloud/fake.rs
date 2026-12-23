//! 云端转写模拟服务（[`FakeCloud`]）：支持按脚本回放结局，或按真实响应形状自动作答。

use std::{
    collections::{HashMap, VecDeque},
    fmt, fs,
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use ureq::http::Uri;

use super::transport::{Body, Fault, Method, Request, Response, SendError, Transport};

const FALLBACK_DURATION_MS: u64 = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Policy,
    Upload,
    Submit,
    Poll,
    Fetch,
    Flash,
    OpenAi,
}

pub enum Outcome {
    Reply(u16, Vec<u8>, Option<Duration>),
    NotSent(Fault),
    Unknown(Fault),
    Echo,
    Hook(Arc<dyn Fn() + Send + Sync>),
    HookThen(Arc<dyn Fn() + Send + Sync>, Box<Outcome>),
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reply(status, body, retry_after) => f
                .debug_tuple("Reply")
                .field(status)
                .field(&body.len())
                .field(retry_after)
                .finish(),
            Self::NotSent(fault) => f.debug_tuple("NotSent").field(fault).finish(),
            Self::Unknown(fault) => f.debug_tuple("Unknown").field(fault).finish(),
            Self::Echo => f.write_str("Echo"),
            Self::Hook(_) => f.write_str("Hook(<fn>)"),
            Self::HookThen(_, outcome) => f.debug_tuple("HookThen").field(outcome).finish(),
        }
    }
}

/// 模拟服务收到的请求记录；不记录 Key，只记录是否携带。
#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: Method,
    pub route: Route,
    pub headers: Vec<String>,
    pub has_key: bool,
    pub timeout: Duration,
    pub body: Vec<u8>,
}

/// 模拟回答用的单句稿子。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptLine {
    pub speaker: Option<u32>,
    pub text: String,
}

pub struct FakeCloud {
    simulated: bool,
    fake_encoding: bool,
    encode_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    state: Mutex<State>,
}

struct State {
    requests: Vec<RecordedRequest>,
    outcomes: HashMap<Route, VecDeque<Outcome>>,
    script: Option<Vec<ScriptLine>>,
    next_id: u64,
    uploads: HashMap<String, u64>,
    tasks: HashMap<String, FakeTask>,
}

struct FakeTask {
    duration_ms: u64,
    language: Option<String>,
    polls: u32,
}

impl fmt::Debug for FakeCloud {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeCloud")
            .field("simulated", &self.simulated)
            .finish_non_exhaustive()
    }
}

impl FakeCloud {
    /// 全自动按真服务形状作答，不计费（`is_simulated() == true`）。
    pub fn echo() -> Self {
        Self::new(true, HashMap::new())
    }

    /// 按路径排结局；未排到的请求照 Echo 作答（`is_simulated() == false`）。
    pub fn scripted(steps: impl IntoIterator<Item = (Route, Outcome)>) -> Self {
        let mut outcomes: HashMap<Route, VecDeque<Outcome>> = HashMap::new();
        for (route, outcome) in steps {
            outcomes.entry(route).or_default().push_back(outcome);
        }
        Self::new(false, outcomes)
    }

    fn new(simulated: bool, outcomes: HashMap<Route, VecDeque<Outcome>>) -> Self {
        Self {
            simulated,
            fake_encoding: false,
            encode_hook: None,
            state: Mutex::new(State {
                requests: Vec::new(),
                outcomes,
                script: None,
                next_id: 0,
                uploads: HashMap::new(),
                tasks: HashMap::new(),
            }),
        }
    }

    /// 只测试任务流程时，用带时长的模拟容器代替系统编码。
    pub fn with_fake_encoding(mut self) -> Self {
        self.fake_encoding = true;
        self
    }

    /// 每次模拟编码时跑一遍（如拨快时钟）。
    pub fn with_encode_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.encode_hook = Some(Arc::new(hook));
        self
    }

    /// 设定自动作答时使用的自定义稿子。
    pub fn with_script(self, lines: Vec<ScriptLine>) -> Self {
        self.set_script(lines);
        self
    }

    /// 运行中替换自动作答的稿子。
    pub fn set_script(&self, lines: Vec<ScriptLine>) {
        self.state.lock().unwrap().script = Some(lines);
    }

    /// 按收到顺序返回全部请求记录（不含 Key）。
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }

    /// 返回某条路收到的请求次数。
    pub fn count(&self, route: Route) -> usize {
        self.state
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.route == route)
            .count()
    }
}

impl Transport for FakeCloud {
    fn send(&self, request: Request<'_>) -> Result<Response, SendError> {
        if let Some(cancel) = request.cancel
            && cancel.is_cancelled()
        {
            return Err(SendError::Cancelled);
        }
        let route =
            detect_route(request.method, request.url).ok_or(SendError::NotSent(Fault::Invalid))?;
        let (body_bytes, raw_file_bytes) = read_request_body(&request)?;
        let recorded = RecordedRequest {
            method: request.method,
            route,
            headers: request
                .headers
                .iter()
                .map(|(n, _)| (*n).to_owned())
                .collect(),
            has_key: request.key.is_some(),
            timeout: request.timeout,
            body: body_bytes.clone(),
        };

        let mut outcome = {
            let mut state = self.state.lock().unwrap();
            state.requests.push(recorded);
            state
                .outcomes
                .get_mut(&route)
                .and_then(VecDeque::pop_front)
                .unwrap_or(Outcome::Echo)
        };

        while let Outcome::HookThen(hook, next) = outcome {
            hook();
            outcome = *next;
        }
        match outcome {
            Outcome::HookThen(..) => unreachable!(),
            Outcome::Reply(status, body, retry_after) => Ok(Response {
                status,
                body,
                retry_after,
            }),
            Outcome::NotSent(fault) => Err(SendError::NotSent(fault)),
            Outcome::Unknown(fault) => Err(SendError::Unknown(fault)),
            Outcome::Echo => {
                let mut state = self.state.lock().unwrap();
                Ok(state.echo(route, request.url, &body_bytes, raw_file_bytes.as_deref()))
            }
            Outcome::Hook(hook) => {
                // 释放锁再跑回调，避免回调读写模拟服务或时钟时死锁。
                hook();
                let mut state = self.state.lock().unwrap();
                Ok(state.echo(route, request.url, &body_bytes, raw_file_bytes.as_deref()))
            }
        }
    }

    fn fake_m4a(&self, frames: crate::time::Frame) -> Option<Vec<u8>> {
        if !self.fake_encoding {
            return None;
        }
        if let Some(hook) = &self.encode_hook {
            hook();
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&36u32.to_be_bytes());
        bytes.extend_from_slice(b"moov");
        bytes.extend_from_slice(&28u32.to_be_bytes());
        bytes.extend_from_slice(b"mvhd");
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&crate::time::RATE.to_be_bytes());
        bytes.extend_from_slice(&(frames as u32).to_be_bytes());
        Some(bytes)
    }

    fn is_simulated(&self) -> bool {
        self.simulated
    }
}

impl State {
    fn echo(&mut self, route: Route, url: &str, body: &[u8], raw_file: Option<&[u8]>) -> Response {
        match route {
            Route::Policy => {
                self.next_id += 1;
                let id = self.next_id;
                let payload = json!({
                    "data": {
                        "capacity_limit_mb": 999999,
                        "expire_in_seconds": 300,
                        "max_file_size_mb": 1024,
                        "oss_access_key_id": "fake-ak-id",
                        "policy": "fake-policy-token",
                        "signature": "fake-signature-token",
                        "upload_dir": format!("dashscope-instant/fake/dir-{id}"),
                        "upload_host": "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
                        "x_oss_forbid_overwrite": "true",
                        "x_oss_object_acl": "private"
                    },
                    "request_id": format!("fake-req-policy-{id}")
                });
                json_ok(payload)
            }
            Route::Upload => {
                let duration_ms = raw_file
                    .and_then(m4a_duration_ms)
                    .or_else(|| extract_multipart_file(body).and_then(m4a_duration_ms))
                    .unwrap_or(FALLBACK_DURATION_MS);
                if let Some(key) = extract_multipart_field(body, "key") {
                    self.uploads.insert(format!("oss://{key}"), duration_ms);
                }
                Response {
                    status: 200,
                    body: Vec::new(),
                    retry_after: None,
                }
            }
            Route::Submit => {
                let val: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let oss_url = val["input"]["file_urls"][0].as_str().unwrap_or("");
                let duration_ms = self
                    .uploads
                    .get(oss_url)
                    .copied()
                    .unwrap_or(FALLBACK_DURATION_MS);
                let language = val["parameters"]["language_hints"][0]
                    .as_str()
                    .map(str::to_owned);
                self.next_id += 1;
                let task_id = format!("fake-task-{}", self.next_id);
                self.tasks.insert(
                    task_id.clone(),
                    FakeTask {
                        duration_ms,
                        language,
                        polls: 0,
                    },
                );
                json_ok(json!({
                    "output": {
                        "task_id": task_id,
                        "task_status": "PENDING"
                    },
                    "request_id": format!("fake-req-submit-{}", self.next_id)
                }))
            }
            Route::Poll => {
                let task_id = url.rsplit('/').next().unwrap_or("");
                let Some(task) = self.tasks.get_mut(task_id) else {
                    return Response {
                        status: 404,
                        body: json!({"code": "TaskNotFound", "message": "not found"})
                            .to_string()
                            .into_bytes(),
                        retry_after: None,
                    };
                };
                task.polls += 1;
                if task.polls == 1 {
                    json_ok(json!({
                        "output": {
                            "task_id": task_id,
                            "task_status": "RUNNING"
                        },
                        "request_id": format!("fake-req-poll-{task_id}-1")
                    }))
                } else {
                    let billed = billed_seconds(task.duration_ms);
                    let result_url = format!(
                        "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/fake/{task_id}.json?sig=fake-sig"
                    );
                    json_ok(json!({
                        "model": super::LONG_MODEL,
                        "output": {
                            "task_id": task_id,
                            "task_status": "SUCCEEDED",
                            "results": [{
                                "subtask_status": "SUCCEEDED",
                                "transcription_url": result_url,
                                "usage": {
                                    "duration": billed,
                                    "input_tokens": 0,
                                    "output_tokens": 0,
                                    "total_tokens": 0
                                }
                            }]
                        },
                        "usage": { "duration": billed },
                        "request_id": format!("fake-req-poll-{task_id}-{}", task.polls)
                    }))
                }
            }
            Route::Fetch => {
                let path = url.split('?').next().unwrap_or(url);
                let task_id = path
                    .rsplit('/')
                    .next()
                    .and_then(|s| s.strip_suffix(".json"))
                    .unwrap_or("");
                let (duration_ms, lang) = self
                    .tasks
                    .get(task_id)
                    .map(|t| (t.duration_ms, t.language.clone()))
                    .unwrap_or((FALLBACK_DURATION_MS, None));
                let lines = self.lines_for(lang.as_deref());
                let sentences = build_bailian_sentences(&lines, duration_ms);
                let full_text: String = lines.iter().map(|l| l.text.as_str()).collect();
                json_ok(json!({
                    "properties": {
                        "audio_format": "aac",
                        "channels": [0],
                        "original_duration_in_milliseconds": duration_ms,
                        "original_sampling_rate": 16000
                    },
                    "transcripts": [{
                        "channel_id": 0,
                        "content_duration_in_milliseconds": duration_ms,
                        "sentences": sentences,
                        "text": full_text
                    }],
                    "usage": {
                        "input_tokens": 0,
                        "output_tokens": 0,
                        "total_Tokens": 0
                    }
                }))
            }
            Route::Flash => {
                let val: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let lang = val["parameters"]["language_hints"][0].as_str();
                let audio_data = val["input"]["messages"][0]["content"][0]["input_audio"]["data"]
                    .as_str()
                    .and_then(|s| s.split_once("base64,").map(|(_, b)| b))
                    .and_then(|b64| STANDARD.decode(b64).ok());
                let duration_ms = audio_data
                    .as_deref()
                    .and_then(m4a_duration_ms)
                    .unwrap_or(FALLBACK_DURATION_MS);
                let billed = billed_seconds(duration_ms);
                let lines = self.lines_for(lang);
                let joined_text = join_lines(&lines, lang);
                let words = build_words(&joined_text, 0, duration_ms);
                let sentence = json!({
                    "begin_time": 0,
                    "end_time": duration_ms,
                    "channel_id": 0,
                    "sentence_end": true,
                    "sentence_id": 1,
                    "speaker_id": null,
                    "text": joined_text,
                    "words": words
                });
                json_ok(json!({
                    "output": {
                        "request_id": "fake-req-flash",
                        "sentence": sentence,
                        "text": joined_text
                    },
                    "request_id": "fake-req-flash",
                    "usage": { "duration": billed }
                }))
            }
            Route::OpenAi => {
                let lang = extract_multipart_field(body, "languages[]");
                let duration_ms = extract_multipart_file(body)
                    .and_then(m4a_duration_ms)
                    .unwrap_or(FALLBACK_DURATION_MS);
                let billed = billed_seconds(duration_ms);
                let lines = self.lines_for(lang.as_deref());
                let text = join_lines(&lines, lang.as_deref());
                let code = lang.unwrap_or_else(|| "zh".into());
                json_ok(json!({
                    "languages": [{ "code": code }],
                    "text": text,
                    "usage": {
                        "type": "duration",
                        "seconds": billed
                    }
                }))
            }
        }
    }

    fn lines_for(&self, lang: Option<&str>) -> Vec<ScriptLine> {
        if let Some(custom) = &self.script {
            return custom.clone();
        }
        if lang.is_some_and(|l| l.eq_ignore_ascii_case("en")) {
            vec![
                ScriptLine {
                    speaker: Some(0),
                    text: "Good morning everyone, let us review the audio plan.".into(),
                },
                ScriptLine {
                    speaker: Some(1),
                    text: "Sure, we split local and cloud transcription cleanly.".into(),
                },
            ]
        } else {
            vec![
                ScriptLine {
                    speaker: Some(0),
                    text: "大家好，今天确认一下音频转写方案。".into(),
                },
                ScriptLine {
                    speaker: Some(1),
                    text: "好的，本机和云端分开，长文件支持区分说话人。".into(),
                },
            ]
        }
    }
}

fn json_ok(value: Value) -> Response {
    Response {
        status: 200,
        body: value.to_string().into_bytes(),
        retry_after: None,
    }
}

fn billed_seconds(duration_ms: u64) -> u64 {
    duration_ms.div_ceil(1000).max(1)
}

fn join_lines(lines: &[ScriptLine], lang: Option<&str>) -> String {
    let sep = if lang.is_some_and(|l| l.eq_ignore_ascii_case("en")) {
        " "
    } else {
        ""
    };
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(sep)
}

fn build_bailian_sentences(lines: &[ScriptLine], duration_ms: u64) -> Vec<Value> {
    if lines.is_empty() {
        return Vec::new();
    }
    let count = lines.len() as u64;
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let start = duration_ms * (i as u64) / count;
            let end = duration_ms * (i as u64 + 1) / count;
            let words = build_words(&line.text, start, end);
            json!({
                "begin_time": start,
                "end_time": end,
                "sentence_id": i + 1,
                "speaker_id": line.speaker.unwrap_or(0),
                "text": line.text,
                "words": words
            })
        })
        .collect()
}

/// 生成能与原文精确对上的逐词数组：英文按空格切（不带尾随空格），中文按字词切分。
fn build_words(text: &str, start_ms: u64, end_ms: u64) -> Vec<Value> {
    let tokens: Vec<(&str, &str)> = if text.contains(' ') {
        text.split(' ')
            .filter(|w| !w.is_empty())
            .map(split_trailing_punct)
            .collect()
    } else {
        let mut out = Vec::new();
        let mut start = 0usize;
        for (idx, ch) in text.char_indices() {
            let next = idx + ch.len_utf8();
            if is_cjk_or_ascii_punct(ch) {
                if start < idx {
                    out.push((&text[start..idx], &text[idx..next]));
                } else {
                    out.push(("", &text[idx..next]));
                }
                start = next;
            }
        }
        if start < text.len() {
            out.push((&text[start..], ""));
        }
        out
    };
    if tokens.is_empty() {
        return Vec::new();
    }
    let span = end_ms.saturating_sub(start_ms);
    let n = tokens.len() as u64;
    tokens
        .into_iter()
        .enumerate()
        .map(|(i, (word, punct))| {
            let wb = start_ms + span * (i as u64) / n;
            let we = start_ms + span * (i as u64 + 1) / n;
            json!({
                "begin_time": wb,
                "end_time": we,
                "text": word,
                "punctuation": punct
            })
        })
        .collect()
}

fn split_trailing_punct(token: &str) -> (&str, &str) {
    let split_at = token
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_cjk_or_ascii_punct(c))
        .last()
        .map_or(token.len(), |(i, _)| i);
    (&token[..split_at], &token[split_at..])
}

fn is_cjk_or_ascii_punct(c: char) -> bool {
    c.is_ascii_punctuation() || matches!(c, '，' | '。' | '？' | '！' | '、' | '；' | '：')
}

fn detect_route(method: Method, url: &str) -> Option<Route> {
    let uri: Uri = url.parse().ok()?;
    let path = uri.path();
    if path.ends_with("/v1/audio/transcriptions") {
        return Some(Route::OpenAi);
    }
    if path.ends_with("/api/v1/services/aigc/multimodal-generation/generation") {
        return Some(Route::Flash);
    }
    if path.ends_with("/api/v1/uploads") {
        return Some(Route::Policy);
    }
    if path.ends_with("/api/v1/services/audio/asr/transcription") {
        return Some(Route::Submit);
    }
    if path.contains("/api/v1/tasks/") {
        return Some(Route::Poll);
    }
    match method {
        Method::Post => Some(Route::Upload),
        Method::Get => Some(Route::Fetch),
    }
}

fn read_request_body(request: &Request<'_>) -> Result<(Vec<u8>, Option<Vec<u8>>), SendError> {
    match request.body {
        Body::Empty => Ok((Vec::new(), None)),
        Body::Bytes(b) => Ok((b.to_vec(), None)),
        Body::File { head, file, tail } => {
            if let Some(cancel) = request.cancel
                && cancel.is_cancelled()
            {
                return Err(SendError::Cancelled);
            }
            let file_bytes = fs::read(file).map_err(|_| SendError::NotSent(Fault::Invalid))?;
            let mut combined = Vec::with_capacity(head.len() + file_bytes.len() + tail.len());
            combined.extend_from_slice(head);
            combined.extend_from_slice(&file_bytes);
            combined.extend_from_slice(tail);
            Ok((combined, Some(file_bytes)))
        }
    }
}

fn extract_multipart_field(body: &[u8], name: &str) -> Option<String> {
    let marker = format!("name=\"{name}\"\r\n\r\n");
    let pos = find_subslice(body, marker.as_bytes())?;
    let rest = &body[pos + marker.len()..];
    let end = find_subslice(rest, b"\r\n--")?;
    std::str::from_utf8(&rest[..end]).ok().map(str::to_owned)
}

fn extract_multipart_file(body: &[u8]) -> Option<&[u8]> {
    let marker = b"name=\"file\";";
    let pos = find_subslice(body, marker)?;
    let rest = &body[pos + marker.len()..];
    let headers_end = find_subslice(rest, b"\r\n\r\n")?;
    let content = &rest[headers_end + 4..];
    let end = find_subslice(content, b"\r\n--")?;
    Some(&content[..end])
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// 纯 Rust 解析 ISO BMFF / M4A 的 `moov/mvhd` 时长（毫秒）。
pub(crate) fn m4a_duration_ms(data: &[u8]) -> Option<u64> {
    let moov = find_box(data, b"moov")?;
    let mvhd = find_box(moov, b"mvhd")?;
    let version = *mvhd.first()?;
    let (timescale, duration) = match version {
        0 if mvhd.len() >= 20 => (
            u32::from_be_bytes(mvhd[12..16].try_into().ok()?),
            u64::from(u32::from_be_bytes(mvhd[16..20].try_into().ok()?)),
        ),
        1 if mvhd.len() >= 32 => (
            u32::from_be_bytes(mvhd[20..24].try_into().ok()?),
            u64::from_be_bytes(mvhd[24..32].try_into().ok()?),
        ),
        _ => return None,
    };
    if timescale == 0 || duration == 0 {
        return None;
    }
    let ms = (u128::from(duration) * 1000 + u128::from(timescale) / 2) / u128::from(timescale);
    u64::try_from(ms).ok()
}

fn find_box<'a>(data: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?);
        let kind = &data[pos + 4..pos + 8];
        let (header, size) = if size32 == 1 {
            if pos + 16 > data.len() {
                return None;
            }
            let size64 = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().ok()?);
            (16usize, usize::try_from(size64).ok()?)
        } else if size32 == 0 {
            (8usize, data.len() - pos)
        } else {
            (8usize, size32 as usize)
        };
        if size < header || pos + size > data.len() {
            return None;
        }
        if kind == target {
            return Some(&data[pos + header..pos + size]);
        }
        pos += size;
    }
    None
}
