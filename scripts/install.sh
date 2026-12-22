#!/bin/sh
# 装 engine 命令：编 release 版，放到 ~/.local/bin/engine（ENGINE_BIN_DIR 可换地方）。发新版后重跑一次。
# Mac 上找得到 PDFium 静态库（local/pdf/pdfium/，或 PDFIUM_STATIC_LIB_PATH）就带上 pdfium，找不到就装不带的。
set -eu
cd "$(dirname "$0")/.."

features=render
if [ "$(uname)" = Darwin ]; then
  lib="${PDFIUM_STATIC_LIB_PATH:-$PWD/local/pdf/pdfium/pdfium-mac-arm64/lib}"
  if [ -f "$lib/libpdfium.a" ]; then
    features="$features,pdfium"
    export PDFIUM_STATIC_LIB_PATH="$lib"
  else
    echo "没找到 PDFium 静态库，这次装不带 pdfium 的（取字照样能用；补连字、页面对象、涂黑要它，下载见 engines/pdf/README.md）。" >&2
  fi
fi

cargo build --release --locked -q -p engine-cli --features "$features"

dir="${ENGINE_BIN_DIR:-$HOME/.local/bin}"
mkdir -p "$dir"
# 先放一个新文件再换名：正在跑的旧 engine 不受影响
install -m 755 target/release/engine "$dir/.engine.new"
if [ "$(uname)" = Darwin ]; then
  # 固定签名标识：系统按它认识别模型的主人，每次编的不一样就要重编半分钟，新旧两版同时用还会认不了字
  codesign -f -s - -i io.github.elenskye.engine "$dir/.engine.new" 2>/dev/null
fi
mv -f "$dir/.engine.new" "$dir/engine"
"$dir/engine" version --json

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "注意：$dir 不在 PATH 里。把 export PATH=\"$dir:\$PATH\" 加进 shell 的配置文件（如 ~/.zshrc）。" >&2 ;;
esac
