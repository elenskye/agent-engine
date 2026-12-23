#!/bin/sh
# 一条命令跑完所有引擎的检查（CLAUDE.md「检查」）：排版、各 feature 配置的测试和 clippy。
#   ./scripts/check.sh            全部
#   ./scripts/check.sh pdf word   只跑这几个（core、cli 和 engines/ 下的目录名）
set -eu
cd "$(dirname "$0")/.."
# 测试不碰所有 App 共用的花钱账本（engine-core spend）
ENGINE_LEDGER_DIR=$(mktemp -d "${TMPDIR:-/tmp}/engine-ledger-check.XXXXXX")
export ENGINE_LEDGER_DIR
# 测试不碰共用的网页缓存和 Office 槽位（engine-web、engine-core office）
ENGINE_CACHE_DIR=$(mktemp -d "${TMPDIR:-/tmp}/engine-cache-check.XXXXXX")
ENGINE_OFFICE_DIR=$(mktemp -d "${TMPDIR:-/tmp}/engine-office-check.XXXXXX")
export ENGINE_CACHE_DIR ENGINE_OFFICE_DIR
trap 'rm -rf "$ENGINE_LEDGER_DIR" "$ENGINE_CACHE_DIR" "$ENGINE_OFFICE_DIR"' EXIT
mac=false
[ "$(uname -s)" = "Darwin" ] && mac=true

# 一个包的一种配置：cargo test + clippy -D warnings
run() {
  pkg=$1
  feats=$2
  echo "== $pkg ${feats:-（默认）}"
  if [ -n "$feats" ]; then
    cargo test -q -p "$pkg" --features "$feats"
    cargo clippy -q -p "$pkg" --all-targets --features "$feats" -- -D warnings
  else
    cargo test -q -p "$pkg"
    cargo clippy -q -p "$pkg" --all-targets -- -D warnings
  fi
}

check() {
  case $1 in
    core)
      run engine-core ""
      run engine-core encoding
      run engine-core clean
      run engine-core regex
      ;;
    pdf)
      run engine-pdf ""
      run engine-pdf samples,fake
      if $mac; then
        : "${PDFIUM_STATIC_LIB_PATH:=$PWD/local/pdf/pdfium/pdfium-mac-arm64/lib}"
        export PDFIUM_STATIC_LIB_PATH
        run engine-pdf samples,fake,pdfium
      fi
      if rustup target list --installed 2>/dev/null | grep -q '^aarch64-unknown-linux-gnu$'; then
        cargo clippy -q -p engine-pdf --target aarch64-unknown-linux-gnu --all-targets --features samples,fake -- -D warnings
      fi
      ;;
    web)
      run engine-web ""
      run engine-web fake
      run engine-web fake,render
      ;;
    word)
      run engine-word ""
      run engine-word samples
      if rustup target list --installed 2>/dev/null | grep -q '^aarch64-unknown-linux-gnu$'; then
        cargo clippy -q -p engine-word --target aarch64-unknown-linux-gnu --all-targets --features samples -- -D warnings
      fi
      ;;
    txt)
      run engine-txt ""
      run engine-txt samples
      ;;
    excel)
      run engine-excel ""
      run engine-excel samples
      ;;
    ppt)
      run engine-ppt ""
      run engine-ppt samples
      if rustup target list --installed 2>/dev/null | grep -q '^aarch64-unknown-linux-gnu$'; then
        cargo clippy -q -p engine-ppt --target aarch64-unknown-linux-gnu --all-targets --features samples -- -D warnings
      fi
      ;;
    image)
      run engine-image ""
      run engine-image codecs
      run engine-image svg
      run engine-image codecs,svg
      run engine-image vision
      run engine-image documents
      run engine-image samples
      if rustup target list --installed 2>/dev/null | grep -q '^aarch64-unknown-linux-gnu$'; then
        cargo clippy -q -p engine-image --target aarch64-unknown-linux-gnu --all-targets --features vision -- -D warnings
        cargo clippy -q -p engine-image --target aarch64-unknown-linux-gnu --all-targets --features documents -- -D warnings
        cargo clippy -q -p engine-image --target aarch64-unknown-linux-gnu --all-targets --features samples -- -D warnings
      fi
      ;;
    audio)
      run engine-audio ""
      run engine-audio decode
      run engine-audio cloud
      run engine-audio samples
      run engine-audio samples,stream
      run engine-audio local-sensevoice
      run engine-audio samples,stream,local-sensevoice
      if $mac && [ -f local/audio/engine/lib/libonnxruntime.dylib ] &&
         [ -f local/audio/engine/lib/libsherpa-onnx-c-api.dylib ] &&
         [ -f local/audio/engine/sensevoice/model.int8.onnx ] &&
         [ -f local/audio/engine/sensevoice/tokens.txt ]; then
        ENGINE_AUDIO_DIR="$PWD/local/audio/engine" cargo test -q -p engine-audio --features samples,local-sensevoice --test local_model tool_dialogue_zh -- --ignored
      else
        echo "跳过本机转写真模型样本（未找到库和模型，或非 Mac）。"
      fi
      if rustup target list --installed 2>/dev/null | grep -q '^aarch64-unknown-linux-gnu$'; then
        cargo clippy -q -p engine-audio --target aarch64-unknown-linux-gnu --all-targets -- -D warnings
        cargo clippy -q -p engine-audio --target aarch64-unknown-linux-gnu --all-targets --features decode -- -D warnings
        cargo clippy -q -p engine-audio --target aarch64-unknown-linux-gnu --all-targets --features local-sensevoice -- -D warnings
        if command -v aarch64-linux-gnu-gcc >/dev/null 2>&1; then
          cargo clippy -q -p engine-audio --target aarch64-unknown-linux-gnu --all-targets --features cloud -- -D warnings
          cargo clippy -q -p engine-audio --target aarch64-unknown-linux-gnu --all-targets --features samples,local-sensevoice -- -D warnings
        else
          echo "跳过 audio cloud 的 Linux clippy（ureq rustls/ring 需要 aarch64-linux-gnu-gcc）。"
        fi
      fi
      ;;
    cli)
      run engine-cli ""
      if $mac; then
        : "${PDFIUM_STATIC_LIB_PATH:=$PWD/local/pdf/pdfium/pdfium-mac-arm64/lib}"
        export PDFIUM_STATIC_LIB_PATH
        cargo clippy -q -p engine-cli --all-targets --features pdfium -- -D warnings
      fi
      ;;
    *)
      echo "没有这个引擎：$1" >&2
      exit 2
      ;;
  esac
}

cargo fmt --all --check
if [ $# -eq 0 ]; then
  set -- core pdf web word txt excel ppt image audio cli
fi
for e in "$@"; do
  check "$e"
done
echo "全部通过"
