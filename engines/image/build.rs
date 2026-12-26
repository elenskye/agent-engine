//! 只在给 macOS 编、又开了 `documents` 时把 `src/sys/documents.swift` 编成静态库（竖排和表格识别的 Swift 垫片）。
//! 编不出来（没有 swiftc、SDK 早于 macOS 26）不让整个编译失败：打一条警告，不设 `documents_shim`，
//! 代码退到「认不了竖排和表格」。

use std::path::Path;
use std::process::Command;

const SOURCE: &str = "src/sys/documents.swift";
const LIB: &str = "engine_image_documents";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rustc-check-cfg=cfg(documents_shim)");
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    if env("CARGO_CFG_TARGET_OS") != "macos" || env("CARGO_FEATURE_DOCUMENTS").is_empty() {
        return;
    }
    for name in ["MACOSX_DEPLOYMENT_TARGET", "SDKROOT", "DEVELOPER_DIR"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    match compile(
        &env("RUSTC"),
        &env("TARGET"),
        &env("CARGO_CFG_TARGET_ARCH"),
        &env("OUT_DIR"),
    ) {
        Ok(runtime) => {
            println!("cargo:rustc-cfg=documents_shim");
            println!("cargo:rustc-link-search=native={}", env("OUT_DIR"));
            println!("cargo:rustc-link-lib=static={LIB}");
            for dir in runtime {
                println!("cargo:rustc-link-search=native={dir}");
            }
            // 最低系统早于 macOS 12 时，链接器把 Swift 并发库记成 @rpath；系统自带的在这里。
            println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        }
        Err(reason) => {
            println!("cargo:warning=没编进 Swift 垫片，竖排中文和表格的行列认不出来：{reason}");
        }
    }
}

/// 交回 Swift 库的查找目录。
fn compile(rustc: &str, target: &str, arch: &str, out: &str) -> Result<Vec<String>, String> {
    let run = |command: &mut Command| {
        let output = command.output().map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
        }
        let text = String::from_utf8_lossy(&output.stderr);
        let line = text
            .lines()
            .find(|line| line.contains("error"))
            .or(text.lines().next());
        Err(line.unwrap_or("命令没有成功").to_owned())
    };
    let xcrun = |args: &[&str]| run(Command::new("xcrun").args(["--sdk", "macosx"]).args(args));

    let version =
        run(Command::new(rustc).args(["--print", "deployment-target", "--target", target]))?;
    let version = version.rsplit('=').next().unwrap_or_default();
    let arch = if arch == "aarch64" { "arm64" } else { arch };
    let sdk = xcrun(&["--show-sdk-path"])?;
    let swiftc = xcrun(&["--find", "swiftc"])?;
    run(Command::new(&swiftc)
        .args(["-emit-library", "-static", "-parse-as-library", "-O"])
        .args([
            "-module-name",
            "EngineImageDocuments",
            "-swift-version",
            "6",
        ])
        .args(["-target", &format!("{arch}-apple-macosx{version}")])
        .args(["-sdk", &sdk, "-o", &format!("{out}/lib{LIB}.a"), SOURCE]))?;
    let mut dirs = vec![format!("{sdk}/usr/lib/swift")];
    if let Some(usr) = Path::new(&swiftc).parent().and_then(Path::parent) {
        dirs.push(usr.join("lib/swift/macosx").display().to_string());
    }
    Ok(dirs)
}
