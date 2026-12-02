#!/bin/sh
# 借本机 Microsoft Excel 把生成的样本另存成固定样本（samples/fixed/，提交进 Git），见 samples/README.md。
# 只在 macOS、装了 Excel 时手动跑；第一次会弹「允许控制 Microsoft Excel」和 Excel 的「授予访问权限」。
# 用法：scripts/fixed-samples.sh [样本路径…]（不写就转 samples/out/to-excel.txt 里列的全部）
set -eu

cd "$(dirname "$0")/.."
cargo run -q --features samples --example excel_samples >/dev/null
out="$PWD/samples/fixed"
mkdir -p "$out"
if [ "$#" -gt 0 ]; then list="$*"; else list=$(cat samples/out/to-excel.txt); fi

convert() {
  osascript - "$1" "$out" "$2" "$3" <<'APPLESCRIPT'
on run argv
  set src to item 1 of argv
  set outdir to item 2 of argv
  set base to item 3 of argv
  set pw to item 4 of argv
  -- 另存的路径写成 Mac 的冒号路径，而且要在 tell Excel 外面换好（POSIX 路径、在里面换都会出错或超时）
  set toXlsx to (POSIX file (outdir & "/" & base & ".xlsx")) as text
  set toXls to (POSIX file (outdir & "/" & base & ".xls")) as text
  set toXlsb to (POSIX file (outdir & "/" & base & ".xlsb")) as text
  set toOds to (POSIX file (outdir & "/" & base & ".ods")) as text
  tell application "Microsoft Excel"
    set display alerts to false
    with timeout of 120 seconds
      open workbook workbook file name src
      if pw is "" then
        save workbook as active workbook filename toXlsx file format workbook normal file format
        save workbook as active workbook filename toXls file format Excel98to2004 file format
        save workbook as active workbook filename toXlsb file format Excel binary file format
        -- .ods 不在 Excel 的脚本词典里，用它的格式号 60（xlOpenDocumentSpreadsheet）
        save workbook as active workbook filename toOds file format 60
      else
        save workbook as active workbook filename toXlsx file format workbook normal file format password pw
      end if
      close active workbook saving no
    end timeout
  end tell
end run
APPLESCRIPT
}

for rel in $list; do
  base=$(basename "$rel" .xlsx)
  echo "$rel → $base.xlsx / .xls / .xlsb / .ods"
  convert "$PWD/samples/out/$rel" "$base" ""
done
# 加了打开密码的一份，只用来测「打不开」；密码是测试用的，写在 samples/README.md
if [ "$#" -eq 0 ]; then
  echo "xlsx/platform.xlsx → locked.xlsx（加密码）"
  convert "$PWD/samples/out/xlsx/platform.xlsx" locked engine-excel-test
fi
ls -la "$out"
