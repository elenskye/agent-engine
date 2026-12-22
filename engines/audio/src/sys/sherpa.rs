//! sherpa-onnx v2.0.4 C ABI，仅在 macOS 运行时载入。

use std::{
    ffi::{CStr, CString, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr::{self, NonNull},
    slice,
};

use libloading::Library;

use crate::{Error, local::check_version, time::RATE};

type Str = *const c_char;

#[repr(C)]
struct SenseVoiceConfig {
    model: Str,
    language: Str,
    use_itn: i32,
}

// 未用的子配置按 c-api.h 的大小和对齐留零。只绑定 64 位 macOS 上的 v2.0.4。
#[repr(C)]
struct ModelConfig {
    unused_before_tokens: [u64; 12],
    tokens: Str,
    num_threads: i32,
    debug: i32,
    provider: Str,
    model_type: Str,
    modeling_unit: Str,
    bpe_vocab: Str,
    telespeech_ctc: Str,
    sense_voice: SenseVoiceConfig,
    unused_after_sense_voice: [u64; 43],
}

#[repr(C)]
struct Config {
    sample_rate: i32,
    feature_dim: i32,
    model_config: ModelConfig,
    unused_lm_config: [u64; 2],
    decoding_method: Str,
    max_active_paths: i32,
    hotwords_file: Str,
    hotwords_score: f32,
    rule_fsts: Str,
    rule_fars: Str,
    blank_penalty: f32,
    unused_hr: [u64; 3],
    unused_ctc_fst_decoder: [u64; 2],
}

#[repr(C)]
struct ResultData {
    text: Str,
    timestamps: *const f32,
    count: i32,
    tokens: Str,
    tokens_arr: *const Str,
    json: Str,
    lang: Str,
    emotion: Str,
    event: Str,
    durations: *const f32,
    ys_log_probs: *const f32,
    segment_timestamps: *const f32,
    segment_durations: *const f32,
    segment_texts: Str,
    segment_texts_arr: *const Str,
    segment_count: i32,
}

pub(crate) struct Recognition {
    pub text: String,
    pub language: String,
    pub tokens: Vec<(String, f32)>,
}

type Create = unsafe extern "C" fn(*const Config) -> *mut c_void;
type Destroy = unsafe extern "C" fn(*const c_void);
type CreateStream = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type Accept = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
type Decode = unsafe extern "C" fn(*const c_void, *const c_void);
type GetResult = unsafe extern "C" fn(*const c_void) -> *const ResultData;
type DestroyResult = unsafe extern "C" fn(*const ResultData);

fn library(path: &Path) -> Result<Library, Error> {
    let absolute = path
        .canonicalize()
        .map_err(|_| Error::NoLocalModel("找不到 sherpa-onnx 库".into()))?;
    // 安装目录的可信库；v2.0.4 动态库的 LC_RPATH 是 @loader_path，
    // 依赖的 @rpath/libonnxruntime.dylib 从同一目录解析。
    let lib = unsafe { Library::new(absolute) }
        .map_err(|_| Error::NoLocalModel("载入 sherpa-onnx 库失败".into()))?;
    // 此函数在各版本的 C ABI 一致，返回库持有的 NUL 结尾字符串。
    unsafe {
        let version = lib
            .get::<unsafe extern "C" fn() -> Str>(b"SherpaOnnxGetVersionStr\0")
            .map_err(|_| Error::NoLocalModel("无法确认 sherpa-onnx 版本".into()))?(
        );
        if version.is_null() {
            return Err(Error::NoLocalModel("无法确认 sherpa-onnx 版本".into()));
        }
        check_version(&CStr::from_ptr(version).to_string_lossy())?;
    }
    Ok(lib)
}

pub(crate) fn check(path: &Path) -> Result<(), Error> {
    library(path).map(drop)
}

unsafe extern "C" {
    fn sysctlbyname(
        name: Str,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> i32;
}

fn threads() -> i32 {
    for name in [c"hw.perflevel0.physicalcpu", c"hw.physicalcpu"] {
        let mut count = 0_i32;
        let mut size = size_of::<i32>();
        // 只读系统的物理核心数，缓冲区是对应大小的整数。
        let status = unsafe {
            sysctlbyname(
                name.as_ptr(),
                (&mut count as *mut i32).cast(),
                &mut size,
                ptr::null_mut(),
                0,
            )
        };
        if status == 0 && size == size_of::<i32>() && count > 0 {
            return count.min(4);
        }
    }
    1
}

pub(crate) struct Recognizer {
    handle: NonNull<c_void>,
    destroy: Destroy,
    create_stream: CreateStream,
    destroy_stream: Destroy,
    accept: Accept,
    decode: Decode,
    get_result: GetResult,
    destroy_result: DestroyResult,
    _library: Library,
}

impl Recognizer {
    pub(crate) fn new(
        library_path: &Path,
        model: &Path,
        tokens: &Path,
        language: &CStr,
    ) -> Result<Self, Error> {
        let lib = library(library_path)?;
        let model = CString::new(model.as_os_str().as_bytes())
            .map_err(|_| Error::NoLocalModel("模型路径无效".into()))?;
        let tokens = CString::new(tokens.as_os_str().as_bytes())
            .map_err(|_| Error::NoLocalModel("词表路径无效".into()))?;
        // 已核对版本；所有字段都是 C 指针或数值，清零合法。配置字符串在创建期间有效。
        unsafe {
            let mut config: Config = std::mem::zeroed();
            config.sample_rate = RATE as i32;
            config.feature_dim = 80;
            config.model_config.tokens = tokens.as_ptr();
            config.model_config.num_threads = threads();
            config.model_config.provider = c"cpu".as_ptr();
            config.model_config.sense_voice.model = model.as_ptr();
            config.model_config.sense_voice.language = language.as_ptr();
            config.model_config.sense_voice.use_itn = 1;
            config.decoding_method = c"greedy_search".as_ptr();

            macro_rules! symbol {
                ($name:literal, $type:ty) => {
                    *lib.get::<$type>(concat!($name, "\0").as_bytes())
                        .map_err(|_| Error::NoLocalModel("sherpa-onnx 接口不完整".into()))?
                };
            }
            let create = symbol!("SherpaOnnxCreateOfflineRecognizer", Create);
            let destroy = symbol!("SherpaOnnxDestroyOfflineRecognizer", Destroy);
            let create_stream = symbol!("SherpaOnnxCreateOfflineStream", CreateStream);
            let destroy_stream = symbol!("SherpaOnnxDestroyOfflineStream", Destroy);
            let accept = symbol!("SherpaOnnxAcceptWaveformOffline", Accept);
            let decode = symbol!("SherpaOnnxDecodeOfflineStream", Decode);
            let get_result = symbol!("SherpaOnnxGetOfflineStreamResult", GetResult);
            let destroy_result = symbol!("SherpaOnnxDestroyOfflineRecognizerResult", DestroyResult);
            let handle = NonNull::new(create(&config))
                .ok_or_else(|| Error::NoLocalModel("无法载入 SenseVoice 模型".into()))?;
            Ok(Self {
                handle,
                destroy,
                create_stream,
                destroy_stream,
                accept,
                decode,
                get_result,
                destroy_result,
                _library: lib,
            })
        }
    }

    pub(crate) fn recognize(&mut self, pcm: &[i16]) -> Result<Recognition, Error> {
        let samples: Vec<_> = pcm.iter().map(|&x| f32::from(x) / 32768.0).collect();
        // 识别器持有库且独占使用；PCM 长度由上层限制为 30 秒。
        // stream 和 result 均由本次创建，读完立即按 C API 的所有权约定释放。
        unsafe {
            let stream = (self.create_stream)(self.handle.as_ptr());
            if stream.is_null() {
                return Err(Error::Internal("无法创建识别流".into()));
            }
            (self.accept)(stream, RATE as i32, samples.as_ptr(), samples.len() as i32);
            (self.decode)(self.handle.as_ptr(), stream);
            let result = (self.get_result)(stream);
            (self.destroy_stream)(stream);
            if result.is_null() {
                return Err(Error::Internal("没有识别结果".into()));
            }
            let copied = copy_result(&*result);
            (self.destroy_result)(result);
            copied
        }
    }
}

// 前提：result 是未释放的 v2.0.4 结果，所有非空数组都含 count 个元素，字符串以 NUL 结尾。
unsafe fn copy_result(result: &ResultData) -> Result<Recognition, Error> {
    // 字符串和数组都仅在结果仍存活时读取，复制后不再借用。
    let string = |p: Str| {
        if p.is_null() {
            String::new()
        } else {
            // C API 保证非空字符串指针指向 NUL 结尾的有效内存。
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    let tokens = if result.count == 0 {
        Vec::new()
    } else {
        if result.count < 0 || result.tokens_arr.is_null() || result.timestamps.is_null() {
            return Err(Error::Internal("识别结果缺少 token 时间".into()));
        }
        // 按 C API 给出的 count 和并行数组读，不读取 durations。
        unsafe {
            let tokens = slice::from_raw_parts(result.tokens_arr, result.count as usize);
            let times = slice::from_raw_parts(result.timestamps, result.count as usize);
            tokens
                .iter()
                .zip(times)
                .map(|(&t, &s)| (string(t), s))
                .collect()
        }
    };
    Ok(Recognition {
        text: string(result.text),
        language: string(result.lang),
        tokens,
    })
}

impl Drop for Recognizer {
    fn drop(&mut self) {
        // handle 由 create 返回且只归此对象，库仍在，销毁一次。
        unsafe { (self.destroy)(self.handle.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    #[ignore = "需要本机 v2.0.4 动态库和模型"]
    fn model_load_time() {
        let dir = crate::local::dir();
        let before = std::time::Instant::now();
        let _recognizer = Recognizer::new(
            &dir.join(crate::local::LIBRARY),
            &dir.join(crate::local::MODEL),
            &dir.join(crate::local::TOKENS),
            c"auto",
        )
        .unwrap();
        println!("原生库和模型载入 {:?}", before.elapsed());
    }

    #[test]
    fn c_abi_layout() {
        // 系统 cc + v2.0.4 c-api.h，64 位 macOS，sizeof/offsetof 实测。
        assert_eq!(size_of::<Config>(), 640);
        assert_eq!(size_of::<ModelConfig>(), 520);
        assert_eq!(size_of::<SenseVoiceConfig>(), 24);
        assert_eq!(size_of::<ResultData>(), 128);
        assert_eq!(offset_of!(Config, model_config), 8);
        assert_eq!(offset_of!(Config, decoding_method), 544);
        assert_eq!(offset_of!(Config, unused_hr), 600);
        assert_eq!(offset_of!(Config, unused_ctc_fst_decoder), 624);
        assert_eq!(offset_of!(ModelConfig, tokens), 96);
        assert_eq!(offset_of!(ModelConfig, num_threads), 104);
        assert_eq!(offset_of!(ModelConfig, provider), 112);
        assert_eq!(offset_of!(ModelConfig, sense_voice), 152);
        assert_eq!(offset_of!(ResultData, timestamps), 8);
        assert_eq!(offset_of!(ResultData, tokens_arr), 32);
        assert_eq!(offset_of!(ResultData, lang), 48);
        assert_eq!(offset_of!(ResultData, durations), 72);
    }
}
