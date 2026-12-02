//! 命令行：`engine-excel tools`、`engine-excel describe <工具>`、`engine-excel call <工具> '<JSON>'`（engine-core 的骨架）。

fn main() -> std::process::ExitCode {
    engine_core::cli::run(&engine_excel::tools::toolkit())
}
