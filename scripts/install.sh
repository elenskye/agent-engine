#!/bin/sh
# 装 engine 命令：编 release 版，放到 ~/.local/bin/engine（ENGINE_BIN_DIR 可换地方）。发新版后重跑一次。
# Mac 上找得到 PDFium 静态库（local/pdf/pdfium/，或 PDFIUM_STATIC_LIB_PATH）就带上 pdfium，找不到就装不带的。
#   ./scripts/install.sh --dev   开发版，不碰正式装的：ENGINE_BIN_DIR=<仓库>/local/bin，
#                                ENGINE_AUDIO_DIR=<仓库>/local/audio/engine
set -eu
case "$#:${1:-}" in
  0:) dev=false ;;
  1:--dev) dev=true ;;
  *)
    echo "用法：install.sh [--dev]" >&2
    exit 2
    ;;
esac
# 环境变量里写的相对路径照调用时所在的文件夹算（运行时也这么找），进仓库之前先换成绝对的
for name in ENGINE_AUDIO_DIR ENGINE_BIN_DIR PDFIUM_STATIC_LIB_PATH; do
  eval "value=\${$name:-}"
  case "$value" in
    "" | /*) ;;
    *) eval "$name=\$PWD/\$value" ;;
  esac
done
cd "$(dirname "$0")/.."
if $dev; then
  ENGINE_AUDIO_DIR="$PWD/local/audio/engine"
  ENGINE_BIN_DIR="$PWD/local/bin"
fi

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

# 本机转写在运行时载入库和模型。
if [ "$(uname)" = Darwin ]; then
  audio_source="$PWD/local/audio/engine"
  audio_dir="${ENGINE_AUDIO_DIR:-$HOME/.local/share/engine/audio}"
  checksums="$PWD/engines/audio/models.sha256"
  if [ -d "$audio_dir" ] && (cd "$audio_dir" && shasum -a 256 -c "$checksums" >/dev/null 2>&1); then
    echo "本机转写库和模型已安装。"
  elif [ -f "$audio_source/lib/libonnxruntime.dylib" ] &&
       [ -f "$audio_source/lib/libsherpa-onnx-c-api.dylib" ] &&
       [ -f "$audio_source/sensevoice/model.int8.onnx" ] &&
       [ -f "$audio_source/sensevoice/tokens.txt" ]; then
    # 先在旁边放好、核对过，再一个个换进去；文件夹里别的东西不动。
    mkdir -p "$audio_dir/lib" "$audio_dir/sensevoice"
    staging=$(mktemp -d "$audio_dir/.new.XXXXXX")
    trap 'rm -rf "$staging"' EXIT
    mkdir "$staging/lib" "$staging/sensevoice"
    while read -r _ file; do
      cp -c "$audio_source/$file" "$staging/$file" 2>/dev/null || cp "$audio_source/$file" "$staging/$file"
    done < "$checksums"
    (cd "$staging" && shasum -a 256 -c "$checksums")
    while read -r _ file; do
      mv -f "$staging/$file" "$audio_dir/$file"
    done < "$checksums"
    rm -rf "$staging"
    trap - EXIT
  else
    echo "没找到本机转写库和模型，照常安装 engine；准备方法见 engines/audio/README.md。" >&2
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

if $dev; then
  echo "开发版在 $dir/engine；用它转写时要给 ENGINE_AUDIO_DIR=$ENGINE_AUDIO_DIR。"
  exit 0
fi
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "注意：$dir 不在 PATH 里。把 export PATH=\"$dir:\$PATH\" 加进 shell 的配置文件（如 ~/.zshrc）。" >&2 ;;
esac
