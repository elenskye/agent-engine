//! 分步记时（`examples/measure`，`docs/decisions/0017`「大表」）：feature `samples` 打开、环境变量
//! `ENGINE_EXCEL_STEPS` 设了时，每一步结束把用时打在标准错误上；别的时候什么都不做。

#[cfg(feature = "samples")]
mod on {
    use std::sync::OnceLock;
    use std::time::Instant;

    pub(crate) struct Step {
        label: &'static str,
        start: Option<Instant>,
    }

    fn enabled() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("ENGINE_EXCEL_STEPS").is_some())
    }

    pub(crate) fn step(label: &'static str) -> Step {
        Step {
            label,
            start: enabled().then(Instant::now),
        }
    }

    impl Drop for Step {
        fn drop(&mut self) {
            if let Some(t) = self.start {
                eprintln!("  {:<28} {:>7.3} 秒", self.label, t.elapsed().as_secs_f64());
            }
        }
    }
}

#[cfg(feature = "samples")]
pub(crate) use on::step;

#[cfg(not(feature = "samples"))]
pub(crate) struct Step;

/// 和记时的那份一样有 `Drop`，调用处的 `drop(step)` 两种配置下写法一样。
#[cfg(not(feature = "samples"))]
impl Drop for Step {
    fn drop(&mut self) {}
}

#[cfg(not(feature = "samples"))]
#[inline(always)]
pub(crate) fn step(_: &'static str) -> Step {
    Step
}
