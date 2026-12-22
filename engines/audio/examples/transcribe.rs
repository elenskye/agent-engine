//! 真录音本机验收：反复调用工具直到完成，再导出带逐字时间的稿。
#[cfg(target_os = "macos")]
#[path = "../src/sys/memory_probe.rs"]
mod memory_probe;

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use engine_audio::{
        job::Clock,
        limits::CALL_BUDGET,
        plan::{Params, Plan},
        store::{self, Store, Version},
        time,
        tools::{self, Audio},
    };
    use engine_core::{Cancel, call::LocalHost, spend::Ledger};
    use serde_json::json;
    use std::{
        fmt::Write,
        path::PathBuf,
        sync::Arc,
        time::{Duration, Instant},
    };

    struct BudgetClock {
        start: Instant,
        offset: Duration,
    }
    impl Clock for BudgetClock {
        fn now(&self) -> Duration {
            self.offset + self.start.elapsed()
        }
    }

    let mut args = std::env::args().skip(1);
    let usage = "transcribe <录音> <留底的底> <zh|en|auto> [每次最多几秒] [--on N --off N --silence MS --speech MS --pad MS]";
    let file = PathBuf::from(args.next().ok_or(usage)?);
    let base = PathBuf::from(args.next().ok_or(usage)?);
    let language = args.next().ok_or(usage)?;
    let mut params = Params::DEFAULT;
    let mut seconds = 470u64;
    let mut rest = args.peekable();
    if rest.peek().is_some_and(|s| !s.starts_with("--")) {
        seconds = rest.next().unwrap().parse()?;
    }
    if !(1..=470).contains(&seconds) {
        return Err("每次最多几秒须为 1–470".into());
    }
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or(usage)?;
        match flag.as_str() {
            "--on" => params.on = value.parse()?,
            "--off" => params.off = value.parse()?,
            "--silence" => params.min_silence_ms = value.parse()?,
            "--speech" => params.min_speech_ms = value.parse()?,
            "--pad" => params.pad_ms = value.parse()?,
            _ => return Err(usage.into()),
        }
    }
    if !(0.0..=1.0).contains(&params.off) || !(params.off..=1.0).contains(&params.on) {
        return Err("VAD 阈值须为 0–1，on 不小于 off".into());
    }
    let ledger = Ledger::At(base.clone());
    let store = Store::at(&ledger).unwrap();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let recording = store::fingerprint_file(&file, &cancel)?;
    let mut call = json!({"file":file,"language":language,"fresh":true});
    let mut previous = 0;
    let transcript = loop {
        let start = Instant::now();
        let kit = tools::toolkit_with(Audio {
            ledger: ledger.clone(),
            vad_params: Some(params),
            clock: Some(Arc::new(BudgetClock {
                start,
                offset: CALL_BUDGET - Duration::from_secs(seconds + 10),
            })),
            clock_start: Some(Duration::ZERO),
            ..Default::default()
        });
        let output = kit
            .call("audio_transcribe", &call, &ctx)
            .map_err(|e| format!("{}：{}", e.kind, e.message))?;
        let id = output.data["id"].as_str().unwrap();
        let version = store.version(&recording, id)?;
        let state = version.state();
        let folder = base
            .join("engine-audio/transcripts")
            .join(&recording)
            .join(format!(
                "{}-{}",
                state.settings.fingerprint(),
                state.version
            ));
        let plan: Plan = serde_json::from_slice(&std::fs::read(folder.join("plan.json"))?)?;
        let strong = plan
            .pieces
            .iter()
            .skip(previous as usize)
            .take(state.pieces.saturating_sub(previous) as usize)
            .filter(|p| p.cut[1].is_some())
            .count();
        println!(
            "本次 {:.2}s，新增 {} 片，累计 {}/{} 片，本次强切 {}，峰值 {:.1} MiB",
            start.elapsed().as_secs_f64(),
            state.pieces.saturating_sub(previous),
            state.pieces,
            plan.pieces.len(),
            strong,
            memory_probe::resident_bytes().1 as f64 / 1048576.0
        );
        previous = state.pieces;
        if let Version::Done(f) = version {
            break f.transcript;
        }
        call.as_object_mut().unwrap().extend(
            output
                .next
                .ok_or("partial 缺 next")?
                .as_object()
                .unwrap()
                .clone(),
        );
    };
    let mut text = String::new();
    let mut tsv = String::from("segment\tstart_ms\tend_ms\tword\n");
    for segment in &transcript.segments {
        writeln!(
            text,
            "[{}] {}",
            time::label(segment.start_ms),
            segment.text.replace('\n', " ")
        )?;
        for word in &segment.words {
            writeln!(
                tsv,
                "{}\t{}\t{}\t{}",
                segment.n,
                word.start_ms,
                word.end_ms.map(|ms| ms.to_string()).unwrap_or_default(),
                word.text.replace(['\t', '\r', '\n'], " ")
            )?;
        }
    }
    std::fs::write(base.join("transcript.txt"), text)?;
    std::fs::write(base.join("words.tsv"), tsv)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("本机转写只在 macOS 上能用。");
}
