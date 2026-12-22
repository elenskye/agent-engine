//! engine-image 的竖排识别带一段 Swift：最低系统早于 macOS 12 时，链接器把 Swift 并发库记成 @rpath，
//! 库的 build.rs 管不到最后的程序，所以在这里指到系统自带的那份。

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
