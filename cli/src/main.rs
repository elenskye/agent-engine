//! `engine`：agent-engine 全部引擎的工具。骨架在 engine-core 的 `command`，这里只管造各引擎的工具包、
//! 收到 Ctrl-C / SIGTERM 时取消，和提供各调用方的默认开关规则。

mod defaults;
mod transcripts;

use engine_core::{
    Cancel,
    call::Toolkit,
    command::{self, Context, Kits, Program},
};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    io,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let cancel = Cancel::new();
    let again = Arc::new(AtomicBool::new(false));
    {
        let cancel = cancel.clone();
        // 第一下：取消，工具在下一个检查点停下、交回 cancelled；第二下：直接退出
        let _ = ctrlc::set_handler(move || {
            if again.swap(true, Ordering::SeqCst) {
                std::process::exit(130);
            }
            cancel.cancel();
        });
    }
    // 和其他管理命令一样，允许全局选项放在子命令前。
    let mut command_index = 0;
    while let Some(arg) = args.get(command_index) {
        if arg == "--context" {
            command_index += 2;
        } else if arg == "--json" || arg == "--yes" {
            command_index += 1;
        } else {
            break;
        }
    }
    if args
        .get(command_index)
        .is_some_and(|arg| arg == "transcripts")
    {
        let mut args = args;
        args.remove(command_index);
        return ExitCode::from(transcripts::run(&args, &cancel));
    }
    let program = Program {
        version: engine_core::VERSION,
        features: features(),
        kits: &kits,
        rules: Some(defaults::RULES),
    };
    let code = command::run(
        &program,
        &args,
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
        &cancel,
    );
    ExitCode::from(code)
}

fn features() -> Value {
    json!({
        "pdf": cfg!(target_os = "macos"),
        "audio_local": cfg!(feature = "audio-local"),
        "pdfium": cfg!(feature = "pdfium"),
        "render": cfg!(all(feature = "render", target_os = "macos")),
    })
}

/// 照调用方的 context 造各引擎的工具包。
fn kits(context: &Context) -> Result<Kits<'static>, String> {
    let audio_clock = std::sync::Arc::new(engine_audio::job::SystemClock::default());
    let mut kits: Kits<'static> = Vec::new();
    // 覆盖照各引擎原来的清单认名字（关掉的工具不在覆盖后的清单里）
    let mut known: Vec<String> = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let options = engine_pdf::mathpix::Options {
            app: context.app().into(),
            ledger: context.ledger(),
            ..Default::default()
        };
        let kit = engine_pdf::tools::toolkit_with_mathpix(options);
        push(&mut kits, &mut known, context, kit)?;
    }

    // 网页：页面缓存、站点间隔跨调用有效（磁盘上，几个进程共用）；context 的 web 一段由 engine-web 读
    let web = engine_web::tools::Web::from_context(context.app(), context.ledger(), &context.web)?;
    push(
        &mut kits,
        &mut known,
        context,
        engine_web::tools::toolkit_with(web),
    )?;

    push(
        &mut kits,
        &mut known,
        context,
        engine_word::tools::toolkit(),
    )?;
    push(&mut kits, &mut known, context, engine_txt::tools::toolkit())?;
    push(
        &mut kits,
        &mut known,
        context,
        engine_excel::tools::toolkit(),
    )?;

    push(&mut kits, &mut known, context, engine_ppt::tools::toolkit())?;
    push(
        &mut kits,
        &mut known,
        context,
        engine_image::tools::toolkit(),
    )?;

    let mut audio =
        engine_audio::tools::Audio::from_context(context.app(), context.ledger(), &context.audio)?;
    audio.clock = Some(audio_clock);
    audio.clock_start = Some(std::time::Duration::ZERO);
    push(
        &mut kits,
        &mut known,
        context,
        engine_audio::tools::toolkit_with(audio),
    )?;

    if let Some(name) = context.overrides.keys().find(|name| !known.contains(name)) {
        return Err(format!("context 的 overrides 里有不认得的工具「{name}」。"));
    }
    Ok(kits)
}

/// 一个引擎的工具包：记下它原来清单里的名字，套上调用方给它的覆盖，放进去。
fn push<S: 'static>(
    kits: &mut Kits<'static>,
    known: &mut Vec<String>,
    context: &Context,
    kit: Toolkit<S>,
) -> Result<(), String> {
    known.extend(kit.manifest().iter().map(|spec| spec.name.clone()));
    let overrides = context.overrides_for(kit.manifest());
    kits.push(Box::new(
        kit.with_overrides(&overrides).map_err(|e| e.to_string())?,
    ));
    Ok(())
}
