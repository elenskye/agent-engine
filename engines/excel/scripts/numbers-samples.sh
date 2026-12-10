#!/bin/sh
# 借本机 Numbers 把 Excel 存的固定样本另存成 .numbers（samples/fixed/，提交进 Git），给 tests/old_formats.rs 的
# numbers_files_through_numbers 用（docs/decisions.md「读」）。只在 macOS、装了 Numbers 时手动跑。
# 第一次要先自己打开一次 Numbers、点掉欢迎页；会弹「允许控制 Numbers」。新版的 .app 叫「Numbers Creator Studio」，
# 按 bundle id 找。
# 用法：scripts/numbers-samples.sh [名字…]（不写就转 platform structure date1904）
set -eu

cd "$(dirname "$0")/.."
fixed="$PWD/samples/fixed"
if [ "$#" -gt 0 ]; then list="$*"; else list="platform structure date1904"; fi
id=com.apple.Numbers
[ -d "/Applications/Numbers.app" ] && id=com.apple.iWork.Numbers

for name in $list; do
  osascript - "$fixed/$name.xlsx" "$fixed/$name.numbers" "$id" <<'APPLESCRIPT'
on run argv
  set src to POSIX file (item 1 of argv)
  set dst to POSIX file (item 2 of argv)
  set appId to item 3 of argv
  tell application id appId
    with timeout of 120 seconds
      set d to open src
      save d in dst
      close d saving no
    end timeout
  end tell
end run
APPLESCRIPT
  echo "$name.numbers"
done
