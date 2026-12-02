//! `engine-clean`：清理开发目录（engine-core 的 `clean`，规矩见根 `CLAUDE.md`「五」「清理」）。
//!
//! ```text
//! engine-clean [--start | --round | --release | --all] [--yes] [--quiet] [<目录> …]
//! engine-clean --version
//! ```
//!
//! - 不加档，按 `--all` 列；不加 `--yes` 只列清单，不动手。`--quiet`：没有要清的就什么都不打（开工钩子用）。
//! - 目录省略时是当前目录（仓库根）。
//! - 用 `./scripts/clean.sh` 调它（第一次会 `cargo install` 一份）。

use engine_core::clean::{self, Options, Plan, Tier, human};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut tier = None;
    let mut yes = false;
    let mut quiet = false;
    let mut dirs = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("engine-clean {}", engine_core::VERSION);
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!(
                    "engine-clean [--start | --round | --release | --all] [--yes] [--quiet] [<目录> …]\n\
                     不加档按 --all 列；不加 --yes 只列清单。规矩见 CLAUDE.md「五」「清理」。"
                );
                return ExitCode::SUCCESS;
            }
            "--yes" => yes = true,
            "--quiet" => quiet = true,
            flag if flag.starts_with("--") => match Tier::parse(flag) {
                Some(t) if tier.is_none() => tier = Some(t),
                _ => {
                    eprintln!("参数不对：{flag}（用 --help 看用法）");
                    return ExitCode::from(2);
                }
            },
            dir => dirs.push(PathBuf::from(dir)),
        }
    }
    let tier = tier.unwrap_or(Tier::All);
    if dirs.is_empty() {
        dirs.push(PathBuf::from("."));
    }
    let opts = Options::default();
    let mut plans = Vec::new();
    for dir in &dirs {
        match clean::plan(dir, tier, &opts) {
            Ok(plan) => plans.push(plan),
            Err(e) => {
                eprintln!("{}：{e}", dir.display());
                return ExitCode::from(1);
            }
        }
    }
    plans.push(clean::plan_temp(tier, &opts));

    let total: u64 = plans.iter().map(Plan::bytes).sum();
    if quiet && plans.iter().all(|plan| plan.items.is_empty()) {
        return ExitCode::SUCCESS;
    }
    let mut failed = 0;
    let mut freed = 0;
    for plan in &plans {
        if plan.items.is_empty() && plan.notes.is_empty() {
            continue;
        }
        let name = if Some(&plan.root) == opts.temp_dir.as_ref() {
            "系统临时目录".to_owned()
        } else {
            plan.root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        println!("{name}（{}）", human(plan.bytes()));
        print!("{plan}");
        if yes {
            let applied = clean::apply(plan, &opts);
            freed += applied.bytes();
            for (path, why) in &applied.failed {
                failed += 1;
                println!("  没清掉：{}：{why}", clean::rel(&plan.root, path));
            }
        }
    }
    if total == 0 {
        println!("没有要清的。");
    } else if yes {
        println!(
            "清掉 {}；进废纸篓的在 {}。",
            human(freed),
            opts.trash.display()
        );
    } else {
        println!("一共 {}。只列了清单，加 --yes 才动手。", human(total));
    }
    if failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
