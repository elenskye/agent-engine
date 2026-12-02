//! `engine`：agent-engine 全部引擎的工具。骨架在 engine-core 的 `command`，这里只管造各引擎的工具包、
//! 收到 Ctrl-C / SIGTERM 时取消，和 `engine skills <文件夹>`。

use engine_core::{
    Cancel,
    call::Kit,
    command::{self, Context, Kits, Program},
};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// 给 Agent 的说明，`engine skills` 抄出去的就是这几份（仓库里的 `skills/<引擎>/SKILL.md`）。
const SKILLS: &[(&str, &str)] = &[
    #[cfg(target_os = "macos")]
    ("pdf", include_str!("../../skills/engine-pdf/SKILL.md")),
    ("web", include_str!("../../skills/engine-web/SKILL.md")),
    ("word", include_str!("../../skills/engine-word/SKILL.md")),
    ("txt", include_str!("../../skills/engine-txt/SKILL.md")),
    ("excel", include_str!("../../skills/engine-excel/SKILL.md")),
];

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "skills") {
        return ExitCode::from(skills(&args[1..]));
    }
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
    let program = Program {
        version: engine_core::VERSION,
        features: features(),
        kits: &kits,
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
        "pdfium": cfg!(feature = "pdfium"),
        "render": cfg!(all(feature = "render", target_os = "macos")),
    })
}

/// 照调用方的 context 造各引擎的工具包。
fn kits(context: &Context) -> Result<Kits, String> {
    let mut kits: Kits = Vec::new();
    // 覆盖照各引擎原来的清单认名字（关掉的工具不在覆盖后的清单里）
    let mut known: Vec<String> = Vec::new();
    let mut add = |kits: &mut Vec<Box<dyn Kit>>, manifest: Vec<String>, kit: Box<dyn Kit>| {
        known.extend(manifest);
        kits.push(kit);
    };

    #[cfg(target_os = "macos")]
    {
        let options = engine_pdf::mathpix::Options {
            app: context.app().into(),
            ledger: context.ledger(),
            ..Default::default()
        };
        let kit = engine_pdf::tools::toolkit_with_mathpix(options);
        let names = kit
            .manifest()
            .iter()
            .map(|spec| spec.name.clone())
            .collect();
        let overrides = context.overrides_for(kit.manifest());
        let kit = kit.with_overrides(&overrides).map_err(|e| e.to_string())?;
        add(&mut kits, names, Box::new(kit));
    }

    let mut web = engine_web::tools::Web {
        app: context.app().into(),
        ledger: context.ledger(),
        ..Default::default()
    };
    for (key, value) in &context.web {
        match (key.as_str(), value) {
            ("seen_urls", Value::Array(urls)) => {
                let seen = engine_web::SeenUrls::new();
                for url in urls.iter().filter_map(Value::as_str) {
                    seen.add(url);
                }
                web.seen = Some(Arc::new(seen));
            }
            ("article", Value::Bool(on)) => web.app_article = *on,
            _ => {
                return Err(format!(
                    "context 的 web 里有不认得的「{key}」，或者它的值不对。"
                ));
            }
        }
    }
    let kit = engine_web::tools::toolkit_with(web);
    let names = kit
        .manifest()
        .iter()
        .map(|spec| spec.name.clone())
        .collect();
    let overrides = context.overrides_for(kit.manifest());
    let kit = kit.with_overrides(&overrides).map_err(|e| e.to_string())?;
    add(&mut kits, names, Box::new(kit));

    let kit = engine_word::tools::toolkit();
    let names = kit
        .manifest()
        .iter()
        .map(|spec| spec.name.clone())
        .collect();
    let overrides = context.overrides_for(kit.manifest());
    let kit = kit.with_overrides(&overrides).map_err(|e| e.to_string())?;
    add(&mut kits, names, Box::new(kit));

    let kit = engine_txt::tools::toolkit();
    let names = kit
        .manifest()
        .iter()
        .map(|spec| spec.name.clone())
        .collect();
    let overrides = context.overrides_for(kit.manifest());
    let kit = kit.with_overrides(&overrides).map_err(|e| e.to_string())?;
    add(&mut kits, names, Box::new(kit));

    let kit = engine_excel::tools::toolkit();
    let names = kit
        .manifest()
        .iter()
        .map(|spec| spec.name.clone())
        .collect();
    let overrides = context.overrides_for(kit.manifest());
    let kit = kit.with_overrides(&overrides).map_err(|e| e.to_string())?;
    add(&mut kits, names, Box::new(kit));

    if let Some(name) = context.overrides.keys().find(|name| !known.contains(name)) {
        return Err(format!("context 的 overrides 里有不认得的工具「{name}」。"));
    }
    Ok(kits)
}

/// `engine skills <文件夹>`：把给 Agent 的说明写进 `<文件夹>/.claude/skills/engine-<引擎>/SKILL.md`。
/// Pith 初始化的项目里 `.claude/skills` 链到 `skills/`，就写进那里。只动 `engine-*` 这几个文件夹。
fn skills(args: &[OsString]) -> u8 {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    let [dir] = args else {
        let _ = writeln!(stderr, "用法：engine skills <文件夹>");
        return 2;
    };
    let root = Path::new(dir);
    if !root.is_dir() {
        let _ = writeln!(stderr, "没有这个文件夹：{}", root.display());
        return 2;
    }
    let base = root.join(".claude").join("skills");
    for (engine, text) in SKILLS {
        let folder = base.join(format!("engine-{engine}"));
        let file = folder.join("SKILL.md");
        if let Err(error) = fs::create_dir_all(&folder).and_then(|()| fs::write(&file, text)) {
            let _ = writeln!(stderr, "写不进 {}：{error}", file.display());
            return 1;
        }
        let _ = writeln!(stdout, "{}", file.display());
    }
    0
}
