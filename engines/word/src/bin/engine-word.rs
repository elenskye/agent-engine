//! 命令行：`engine-word tools`、`engine-word describe <工具>`、`engine-word call <工具> '<JSON>'`（engine-core 的骨架）。

fn main() -> std::process::ExitCode {
    engine_core::cli::run(&engine_word::tools::toolkit())
}
