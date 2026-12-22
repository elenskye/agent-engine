//! 本机的 Word（core 的槽位，只在 Mac）。脚本实测过的写法见 `docs/decisions.md`「借本机 Word 和 Pages」：
//! - 域按「故事」更新：`get story range` 拿正文、脚注、尾注、文本框、各种页眉页脚，`next story range` 接着走；
//!   每个域只问种类（`field type`，不读域代码）再 `update field`：一个域一次 Apple Event 就要几十毫秒，大论文上读代码、
//!   一遍遍走会拖到几分钟。次序：题注编号（`SEQ`）→ 目录和图表目录整个 `update` → 别的域（交叉引用拿到的是新编号，
//!   页码是目录换了以后的）→ 目录页码 `update page numbers`。会弹框、读别的文件、引文插件的域（`ASK`、`FILLIN`、
//!   `INCLUDE*`、`ADDIN`……）和超链接不更新。
//! - 页数跟着窗口怎么显示走：显示隐藏文字、草稿视图时 Word 按那样分页，数出来的页数和目录页码都跟印出来的不一样。
//!   所以先把这份副本的窗口调成页面视图、不显示域代码和隐藏文字（`asPrinted`），做完调回去（`putBack`）。
//! - 页数 `compute statistics … statistic pages`（先 `repaginate`），字数 `statistic words`，每节最后一页
//!   `get range information (text object of section i) information type active end page number`。
//! - 打开之前就关掉提示（`display alerts`，和 `word_pages` 同一个做法，`docs/decisions.md`「借本机 Word 和 Pages」：打开时的对话框会挡住后面的一切），
//!   更新时关掉修订（`track revisions`，不然更新会记成修订），做完把提示改回原来的。
//! - 出错照 `word_pages` 的那一套（`pages::from_office`：`word_busy`、`word_stuck`、`word_failed`）。
//! - 转格式：先 `save as … format document` 原样存一份（文档随之改名），更新后再存一份。

use super::{Job, Saved, Word};
use crate::{Cancel, Result};

/// 本机装的 Word
pub struct LocalWord;

impl Word for LocalWord {
    fn update(&self, copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved> {
        imp::update(copy, ext, job, cancel)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::time::Duration;

    use engine_core::office;

    use super::super::{Job, Saved};
    use crate::{Cancel, Error, Result};

    /// 整段脚本的时限（脚本里的 `with timeout` 比它短一点）
    const LIMIT: Duration = Duration::from_secs(600);

    /// 记下原来的提示设置、改成不提示，交回原来的（固定的词，同 `pages::word`）
    const QUIET: &str = r#"tell application "Microsoft Word"
with timeout of 30 seconds
set a to display alerts
set display alerts to alerts none
if a is alerts all then return "all"
if a is alerts message box then return "message box"
return "none"
end timeout
end tell"#;

    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set doToc to (item 2 of argv is "1")
set doFields to (item 3 of argv is "1")
set outPath to item 4 of argv
set basePath to item 5 of argv
set baseName to item 6 of argv
set doSeq to (item 7 of argv is "1")
tell application "Microsoft Word"
with timeout of 580 seconds
set was to display alerts
set display alerts to alerts none
set looks to {}
set d to missing value
try
repeat 300 times
if (exists document docName) then exit repeat
delay 0.2
end repeat
if not (exists document docName) then
set display alerts to was
return "missing"
end if
set d to document docName
if basePath is not "" then
save as d file name basePath file format format document
set d to document baseName
end if
set looks to my asPrinted(d)
try
set track revisions of d to false
end try
set n to 0
if doFields and doSeq then set n to n + (my pass(d, 1))
if doToc then
repeat with i from 1 to (count of tables of figures of d)
try
update (table of figures i of d)
set n to n + 1
end try
end repeat
repeat with i from 1 to (count of tables of contents of d)
try
update (table of contents i of d)
set n to n + 1
end try
end repeat
end if
if doFields then
if doSeq then
set n to n + (my pass(d, 2))
else
set n to n + (my pass(d, 3))
end if
end if
if doToc then
repeat with i from 1 to (count of tables of contents of d)
try
update page numbers (table of contents i of d)
end try
end repeat
repeat with i from 1 to (count of tables of figures of d)
try
update page numbers (table of figures i of d)
end try
end repeat
end if
repaginate d
set out to "pages" & tab & (compute statistics d statistic statistic pages) & linefeed
try
set out to out & "words" & tab & (compute statistics d statistic statistic words) & linefeed
end try
repeat with i from 1 to (count of sections of d)
set out to out & "section" & tab & (get range information (text object of section i of d) information type active end page number) & linefeed
end repeat
set out to out & "updated" & tab & n & linefeed
if outPath is not "" then save as d file name outPath file format format document
my putBack(d, looks)
set display alerts to was
return out
on error e number k
my putBack(d, looks)
set display alerts to was
error e number k
end try
end timeout
end tell
end run

-- 这份的窗口照印出来的样子显示，交回原来的四样
on asPrinted(d)
set looks to {}
tell application "Microsoft Word"
try
set v to view of active window of d
set looks to {view type of v, show field codes of v, show hidden text of v, show all of v}
set show all of v to false
set show hidden text of v to false
set show field codes of v to false
set view type of v to print view
end try
end tell
return looks
end asPrinted

on putBack(d, looks)
if (count of looks) is not 4 then return
tell application "Microsoft Word"
try
set v to view of active window of d
set view type of v to item 1 of looks
set show field codes of v to item 2 of looks
set show hidden text of v to item 3 of looks
set show all of v to item 4 of looks
end try
end tell
end putBack

-- mode 1：题注编号（SEQ）；mode 2：别的（目录、不更新的那几种除外）；mode 3：mode 2 连 SEQ（没先走 mode 1 时）。按种类分，不读域代码（一个域一次 Apple Event）
on pass(d, mode)
set n to 0
tell application "Microsoft Word"
set never to {field toc, field ask, field fill in, field addin, field include text, field include picture, field include, field link, field dde, field ddeauto, field database, field import, field auto text, field auto text list, field macro button, field go to button, field print, field embed, field hyperlink}
set kinds to {main text story, footnotes story, endnotes story, text frame story, primary header story, primary footer story, first page header story, first page footer story, even pages header story, even pages footer story}
end tell
repeat with storyKind in kinds
set r to missing value
tell application "Microsoft Word"
try
set r to get story range d story type storyKind
get r
on error
set r to missing value
end try
end tell
repeat 500 times
if r is missing value then exit repeat
set k to 0
tell application "Microsoft Word"
try
set k to count of fields of r
end try
end tell
repeat with i from 1 to k
set go to false
tell application "Microsoft Word"
try
set f to field i of r
set t to field type of f
if mode is 1 then
set go to (t is field sequence)
else if mode is 2 then
set go to (t is not field sequence) and (never does not contain t)
else
set go to (never does not contain t)
end if
if go then
update field f
end if
end try
end tell
if go then set n to n + 1
end repeat
tell application "Microsoft Word"
try
set r2 to next story range of r
get r2
set r to r2
on error
set r to missing value
end try
end tell
end repeat
end repeat
return n
end pass"#;

    pub(super) fn update(copy: &[u8], ext: &str, job: &Job, cancel: &Cancel) -> Result<Saved> {
        let mut slot = office::Slot::take(office::App::Word, cancel).map_err(borrowed)?;
        let was = slot
            .script(QUIET, &[], Duration::from_secs(45))
            .map_err(borrowed)?;
        let out = run(&mut slot, copy, ext, job);
        // 改回原来的提示设置（尽力而为）
        let level = match was.as_str() {
            "all" => "alerts all",
            "message box" => "alerts message box",
            _ => "alerts none",
        };
        if level != "alerts none" {
            let _ = slot.script(
                &format!(
                    "tell application \"Microsoft Word\"\nwith timeout of 10 seconds\nset display alerts to {level}\nend timeout\nend tell"
                ),
                &[],
                Duration::from_secs(15),
            );
        }
        out
    }

    fn run(slot: &mut office::Slot, copy: &[u8], ext: &str, job: &Job) -> Result<Saved> {
        let path = slot.put(ext, copy).map_err(borrowed)?;
        let base = job.base.then(|| slot.reserve("docx"));
        let out = job.save.then(|| slot.reserve("docx"));
        for p in base.iter().chain(out.iter()) {
            slot.renamed(p);
        }
        slot.open(&path).map_err(borrowed)?;
        let name = office::Slot::name(&path);
        let s = |p: &Option<std::path::PathBuf>| {
            p.as_ref()
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned())
        };
        let n = |p: &Option<std::path::PathBuf>| {
            p.as_ref()
                .map_or_else(String::new, |p| office::Slot::name(p))
        };
        let flag = |b: bool| if b { "1" } else { "0" };
        let args = [
            name.clone(),
            flag(job.toc).to_string(),
            flag(job.fields).to_string(),
            s(&out),
            s(&base),
            n(&base),
            // 没有题注编号就不用先走一遍（一个域一次 Apple Event，省一遍）
            flag(ext != "docx" || has_seq(copy)).to_string(),
        ];
        let said = slot
            .script(
                SCRIPT,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
                LIMIT,
            )
            .map_err(borrowed)?;
        if said == "missing" {
            return Err(crate::pages::failed(
                "Word 没能打开这份文件（可能要修复、要密码，或格式不认）",
            ));
        }
        let mut saved = Saved::default();
        for line in said.lines() {
            let (k, v) = line.split_once('\t').unwrap_or((line, ""));
            let num = v.trim().parse::<usize>().ok();
            match k {
                "pages" => saved.pages = num.unwrap_or(0),
                "words" => saved.words = num,
                "section" => saved.section_ends.extend(num),
                _ => {}
            }
        }
        if let Some(p) = &out {
            saved.updated = Some(slot.read(p).map_err(borrowed)?);
        }
        if let Some(p) = &base {
            saved.base = Some(slot.read(p).map_err(borrowed)?);
        }
        Ok(saved)
    }

    /// 副本里有没有 `SEQ` 域（正文、脚注尾注、页眉页脚）
    fn has_seq(copy: &[u8]) -> bool {
        let Ok(pkg) = crate::package::Package::read(copy) else {
            return true;
        };
        let re = regex::Regex::new(r#"(?:instrText[^>]*>|instr=")\s*SEQ\s"#).expect("正则");
        pkg.names()
            .iter()
            .filter(|n| n.starts_with("word/") && n.ends_with(".xml"))
            .any(|n| pkg.get_str(n).is_ok_and(|x| re.is_match(&x)))
    }

    fn borrowed(e: office::Error) -> Error {
        crate::pages::from_office(e)
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::super::{Job, Saved};
    use crate::{Cancel, Error, Result};

    pub(super) fn update(_: &[u8], _: &str, _: &Job, _: &Cancel) -> Result<Saved> {
        Err(Error::Unsupported("只有 Mac 上能借本机的 Word".into()))
    }
}
