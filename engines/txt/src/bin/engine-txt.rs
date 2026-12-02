//! 命令行：`engine-txt tools`、`engine-txt describe <工具>`、`engine-txt call <工具> '<JSON>'`（engine-core 的骨架）。

fn main() -> std::process::ExitCode {
    engine_core::cli::run(&engine_txt::tools::toolkit())
}
