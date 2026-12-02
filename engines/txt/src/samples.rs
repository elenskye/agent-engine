//! 生成样本（feature `samples`）：现拼，文字是为本仓库写的，提交得了。
//!
//! `generate()` 交回每份样本的文件名、字节和期望的结果；`write_all` 落到目录里（`examples/samples` 写 `samples/out/`）。
//! 设计见 `docs/design.md` §5。EPUB 的样本在 `samples/epub.rs`（v0.3.0 Phase 1）。

pub mod epub;

use std::io;
use std::path::{Path, PathBuf};

use encoding_rs::{BIG5, Encoding as Enc, GB18030, GBK, SHIFT_JIS, WINDOWS_1252};

use crate::{DetectedBy, Format, LinkKind, PageSource};

/// 一份样本。
#[derive(Debug, Clone)]
pub struct Sample {
    /// 文件名（带扩展名，决定格式）。
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub expect: Expect,
}

/// 读这份样本应该得到的。
#[derive(Debug, Clone, Default)]
pub struct Expect {
    /// 读得出来时的格式。
    pub format: Option<Format>,
    /// 编码名（encoding_rs 的写法）和认法。
    pub encoding: Option<&'static str>,
    pub by: Option<DetectedBy>,
    /// 读这份样本应报的错误种类（`Error::kind`）。
    pub error: Option<&'static str>,
    /// 统一换行后的全文（纯文本类样本）。
    pub text: Option<String>,
    /// EPUB 的页码从哪来（`None` 是没有页码表）。
    pub page_source: Option<PageSource>,
    /// Markdown 的标签（照 Pomelo 的规则，按出现顺序）。
    pub tags: Option<Vec<&'static str>>,
    /// Markdown 的链接：种类、指向、显示的字，按出现顺序。
    pub links: Option<Vec<(LinkKind, &'static str, &'static str)>>,
}

/// 简体中文，带几个 GB2312 外、GBK 里的字（堃）。
pub const ZH_HANS: &str = "第一章　春天的河\n\n　　河水在三月里涨起来，岸边的柳树刚冒出新芽。镇上的人说，今年的雨来得早。\n\n　　我沿着河堤往北走，路过一座石桥，桥下有人在洗衣服。老李堃在桥头卖茶。\n\nA line in English, with numbers 2026 and “quotes” — and a dash.\n";
/// 繁体中文。
pub const ZH_HANT: &str = "第一章　山城的雨\n\n　　山城的雨總是下個不停，石階上長滿了青苔。茶館裡的老人說，這樣的天氣適合讀書。\n\n　　我撐著傘走過舊街，轉角的書店還開著，櫥窗裡擺著幾本泛黃的詩集。\n";
/// 日文。
pub const JA: &str = "第一章　海辺の町\n\n　朝早く、港には小さな漁船が並んでいた。潮の匂いがする風が、坂道をゆっくり上ってくる。\n\n　駅前の喫茶店で、私は温かいコーヒーを飲みながら手紙を書いた。\n";
/// 法文（Windows-1252）。
pub const FR: &str = "Le café de la place\n\nCe matin, la serveuse a apporté un croissant et un thé brûlant. Les élèves du lycée traversaient la rue en riant.\n\nÀ midi, le marché était déjà fermé.\n";
/// 英文。
pub const EN: &str = "Notes from the harbour\n\nThe boats left early this morning.\nThe wind was cold and the sky was clear.\n\nBy noon the fish market had closed.\n";
/// GB18030 才有的字（四字节）和欧元符号。
pub const ZH_GB18030: &str = "四字节的字：𠮷野家。欧元符号：€。\n\n第二段照常。\n";

/// 带章回的中文小说（`txt_outline` 认出 6 个：楔子、卷一 › 第一回、第二回、卷二 › 第三回）。
pub const CHAPTERS_ZH: &str = "石桥镇记\n\n目录\n楔子\n卷一　春\n第一回　河水涨了　石桥上的人\n第二回　卖茶的老李　洗衣的阿婆\n卷二　夏\n第三回　北边来的风　南边去的船\n\n楔子\n\n　　镇上的人都说，这条河比镇子老。\n\n卷一　春\n\n第一回　河水涨了　石桥上的人\n------------------------------\n　　三月里河水涨起来，岸边的柳树刚冒出新芽。\n　　我沿着河堤往北走，路过一座石桥。\n\n第二回　卖茶的老李　洗衣的阿婆\n\n　　老李在桥头卖茶，阿婆在桥下洗衣服。\n第三回中说的那条船，这里先不提。\n\n卷二　夏\n\n第三回　北边来的风　南边去的船\n\n第三回　北边来的风　南边去的船\n\n　　夏天的风从北边吹过来，船往南边去了。\n";
/// 带章的英文小说（PART ONE › CHAPTER I. The Boats、CHAPTER II. The Wind，PART TWO › CHAPTER III. The Market、Epilogue）。
pub const CHAPTERS_EN: &str = "THE HARBOUR BOOK\n\nContents\n\nCHAPTER I.     The Boats\nCHAPTER II.    The Wind\nCHAPTER III.   The Market\n\nPART ONE\n\nCHAPTER I.\nThe Boats\n\nThe boats left early this morning. Chapter 2 of the log\nrecords the weather.\n\nCHAPTER II. The Wind\n\nThe wind was cold and the sky was clear.\n\nPART TWO\n\nCHAPTER III. The Market\n\nBy noon the fish market had closed.\n\nEpilogue\n\nNothing more happened that year.\n";

/// 全部生成样本。
pub fn generate() -> Vec<Sample> {
    let mut out = vec![
        // 编码
        text(
            "utf8.txt",
            ZH_HANS.as_bytes().to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            ZH_HANS,
        ),
        text(
            "utf8-bom.txt",
            [&[0xEF, 0xBB, 0xBF][..], ZH_HANS.as_bytes()].concat(),
            "UTF-8",
            DetectedBy::Bom,
            ZH_HANS,
        ),
        text(
            "utf16le-bom.txt",
            utf16(ZH_HANS, true, true),
            "UTF-16LE",
            DetectedBy::Bom,
            ZH_HANS,
        ),
        text(
            "utf16be-bom.txt",
            utf16(ZH_HANS, false, true),
            "UTF-16BE",
            DetectedBy::Bom,
            ZH_HANS,
        ),
        text(
            "utf16le.txt",
            utf16(ZH_HANS, true, false),
            "UTF-16LE",
            DetectedBy::Pattern,
            ZH_HANS,
        ),
        text(
            "utf16be.txt",
            utf16(ZH_HANS, false, false),
            "UTF-16BE",
            DetectedBy::Pattern,
            ZH_HANS,
        ),
        text(
            "utf16le-english.txt",
            utf16(EN, true, false),
            "UTF-16LE",
            DetectedBy::Pattern,
            EN,
        ),
        text(
            "utf16be-english.txt",
            utf16(EN, false, false),
            "UTF-16BE",
            DetectedBy::Pattern,
            EN,
        ),
        text(
            "gbk.txt",
            legacy(GBK, ZH_HANS),
            "GBK",
            DetectedBy::Guess,
            ZH_HANS,
        ),
        text(
            "gb18030.txt",
            legacy(GB18030, ZH_GB18030),
            "GBK",
            DetectedBy::Guess,
            ZH_GB18030,
        ),
        text(
            "big5.txt",
            legacy(BIG5, ZH_HANT),
            "Big5",
            DetectedBy::Guess,
            ZH_HANT,
        ),
        text(
            "shift_jis.txt",
            legacy(SHIFT_JIS, JA),
            "Shift_JIS",
            DetectedBy::Guess,
            JA,
        ),
        text(
            "windows-1252.txt",
            legacy(WINDOWS_1252, FR),
            "windows-1252",
            DetectedBy::Guess,
            FR,
        ),
        // 换行
        text(
            "crlf.txt",
            EN.replace('\n', "\r\n").into_bytes(),
            "UTF-8",
            DetectedBy::Valid,
            EN,
        ),
        text(
            "cr.txt",
            EN.replace('\n', "\r").into_bytes(),
            "UTF-8",
            DetectedBy::Valid,
            EN,
        ),
        text(
            "mixed-newlines.txt",
            b"one\r\ntwo\nthree\rfour\n".to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            "one\ntwo\nthree\nfour\n",
        ),
        // 分段
        text(
            "long-line.txt",
            long_line().into_bytes(),
            "UTF-8",
            DetectedBy::Valid,
            &long_line(),
        ),
        text(
            "novel.txt",
            novel().into_bytes(),
            "UTF-8",
            DetectedBy::Valid,
            &novel(),
        ),
        // 带章回的小说（v0.3.2）：书前目录、楔子、卷和回、标题下面的分隔线、紧挨着重复的标题、行首像标题的正文
        text(
            "chapters.txt",
            CHAPTERS_ZH.as_bytes().to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            CHAPTERS_ZH,
        ),
        text(
            "chapters-en.txt",
            CHAPTERS_EN.as_bytes().to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            CHAPTERS_EN,
        ),
        text("empty.txt", vec![], "UTF-8", DetectedBy::Valid, ""),
        // 文件里声明的编码
        text(
            "feed.xml",
            declared_xml(),
            "GBK",
            DetectedBy::Declared,
            &declared_xml_text(),
        ),
        // 不在计划里的扩展名，内容是文字就当 txt
        text(
            "server.log",
            b"2026-11-27 10:00:01 start\n2026-11-27 10:00:02 ready\n".to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            "2026-11-27 10:00:01 start\n2026-11-27 10:00:02 ready\n",
        ),
        text(
            "config.json",
            "{\n  \"name\": \"示例\",\n  \"size\": 3\n}\n"
                .as_bytes()
                .to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            "{\n  \"name\": \"示例\",\n  \"size\": 3\n}\n",
        ),
        text(
            "notes",
            "没有扩展名的笔记。\n\n第二段。\n".as_bytes().to_vec(),
            "UTF-8",
            DetectedBy::Valid,
            "没有扩展名的笔记。\n\n第二段。\n",
        ),
        // 读不了的
        err("binary.bin", binary(), "not_text"),
        err("binary.txt", binary(), "not_text"),
        err("garbled.txt", garbled(), "unknown_encoding"),
        // 别的引擎的
        err(
            "page.html",
            b"<!DOCTYPE html>\n<html><head><title>t</title></head><body><p>hi</p></body></html>\n"
                .to_vec(),
            "other_engine",
        ),
        err(
            "sniff-html",
            b"  <!doctype html>\n<html><body>hi</body></html>\n".to_vec(),
            "other_engine",
        ),
        err(
            "table.csv",
            "书名,作者\n河流,张三\n".as_bytes().to_vec(),
            "other_engine",
        ),
        err(
            "paper.pdf",
            b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<<>>\nendobj\n".to_vec(),
            "other_engine",
        ),
        err(
            "sniff-pdf",
            b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n".to_vec(),
            "other_engine",
        ),
        err(
            "report.docx",
            b"PK\x03\x04\x14\x00\x00\x00\x08\x00word/document.xml".to_vec(),
            "other_engine",
        ),
        err("photo.png", png(), "other_engine"),
    ];
    // 以后的 Phase 读的格式
    out.push(Sample {
        name: "notes.md",
        bytes: MARKDOWN.as_bytes().to_vec(),
        expect: Expect {
            format: Some(Format::Markdown),
            encoding: Some("UTF-8"),
            by: Some(DetectedBy::Valid),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "plain.md",
        bytes: "没有标题的 Markdown。\n\n第二段，有一个[链接](https://example.com)。\n"
            .as_bytes()
            .to_vec(),
        expect: Expect {
            format: Some(Format::Markdown),
            encoding: Some("UTF-8"),
            by: Some(DetectedBy::Valid),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "movie.srt",
        bytes: SRT.replace('\n', "\r\n").into_bytes(),
        expect: Expect {
            format: Some(Format::Subtitles),
            encoding: Some("UTF-8"),
            by: Some(DetectedBy::Valid),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "talk.vtt",
        bytes: VTT.as_bytes().to_vec(),
        expect: Expect {
            format: Some(Format::Subtitles),
            encoding: Some("UTF-8"),
            by: Some(DetectedBy::Valid),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "gbk.srt",
        bytes: legacy(GBK, SRT_SHORT),
        expect: Expect {
            format: Some(Format::Subtitles),
            encoding: Some("GBK"),
            by: Some(DetectedBy::Guess),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "hello.rtf",
        bytes: RTF.as_bytes().to_vec(),
        expect: Expect {
            format: Some(Format::Rtf),
            text: Some("Hello RTF.\n中文测试\n中文。\n".into()),
            ..Expect::default()
        },
    });
    out.push(Sample {
        name: "pomelo-note.md",
        bytes: POMELO.as_bytes().to_vec(),
        expect: Expect {
            format: Some(Format::Markdown),
            encoding: Some("UTF-8"),
            by: Some(DetectedBy::Valid),
            tags: Some(vec!["读书", "读书/小说", "旅行", "读书/笔记"]),
            links: Some(vec![
                (LinkKind::Wiki, "摸鱼读读/夜航西飞", "夜航西飞"),
                (
                    LinkKind::Wiki,
                    "念念不忘/2026-11-02 21:14",
                    "那天晚上记下的话",
                ),
                (LinkKind::Wiki, "飞行与孤独", "飞行与孤独"),
                (
                    LinkKind::Embed,
                    "念念不忘/2026-11-02 21:14",
                    "2026-11-02 21:14",
                ),
                (LinkKind::Image, "夜航西飞读后/图1.png", "河边的照片"),
                (LinkKind::Link, "夜航西飞读后/书摘.pdf", "书摘附件"),
                (LinkKind::Image, "夜航西飞读后/图%202.png", ""),
            ]),
            ..Expect::default()
        },
    });
    out.extend(epub::samples());
    out
}

/// 把全部样本写进 `dir`，交回写了哪些文件。
pub fn write_all(dir: &Path) -> io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let mut paths = vec![];
    for s in generate() {
        let p = dir.join(s.name);
        std::fs::write(&p, &s.bytes)?;
        paths.push(p);
    }
    Ok(paths)
}

pub const MARKDOWN: &str = "---\ntitle: 读书笔记\ndate: 2026-11-27\ntags: [阅读, 笔记]\nauthor: \"某人\"\n---\n\n# 第一章 读书\n\n开头的一段话，说明这份笔记写什么。\n\n## 一、背景\n\n背景的第一段。\n这一段有两行。\n\n背景的第二段，有**粗体**和`代码`。\n\n```rust\n# 这不是标题\nfn main() {}\n```\n\n| 书名 | 作者 |\n| --- | --- |\n| 河流 | 张三 |\n| 山城 | 李四 |\n\n- 第一项\n- 第二项\n  - 嵌套的一项\n\n> 引用的一句话。\n\nSetext 一级标题\n===============\n\nSetext 下的一段。\n\nSetext 二级标题\n---------------\n\n最后一段。\n";

pub const SRT: &str = "1\n00:00:01,000 --> 00:00:04,000\n<i>河水在三月里涨起来。</i>\n\n2\n00:00:04,500 --> 00:00:07,250\n{\\an8}岸边的柳树\n刚冒出新芽。\n\n3\n00:01:02,000 --> 00:01:05,000\n<b>我</b>沿着河堤往北走。\n\n4\n01:02:03,400 --> 01:02:06,100\n远处传来几声汽笛。\n";

pub const SRT_SHORT: &str = "1\n00:00:01,000 --> 00:00:03,000\n镇上的人说，今年的雨来得早。\n\n2\n00:00:03,500 --> 00:00:06,000\n桥下有人在洗衣服。\n";

pub const VTT: &str = "WEBVTT - 讲座字幕\n\nNOTE 这是一条注释，\n不算字幕。\n\n00:01.000 --> 00:04.000\n<v 主讲人>欢迎大家来听讲座。\n\nintro-2\n00:00:04.500 --> 00:00:08.000 align:start position:10%\n今天讲<c.yellow>编码</c>的事。\n\n00:00:09.000 --> 00:00:12.000\n第一件事：<b>先看 BOM</b>。\n";

/// Pomelo 见字如面的写法（`docs/design.md` §3.7）：标签、柚子链接三种和嵌入、高亮和色块、下划线、五种提示框、公式、
/// Mermaid、折叠记号、`:pm-图标:`、附件的相对路径、转义。不是标签的：标题、代码里的、`a//b`、网址里的 `#`。
pub const POMELO: &str = r#"# 夜航西飞读后

#读书 #读书/小说 #读书/小说/

读完 [[摸鱼读读/夜航西飞]]，想起 [[念念不忘/2026-11-02 21:14|那天晚上记下的话]]，也想起上一篇 [[飞行与孤独]]。

## 一、==重点==和颜色<!-- {"fold":true} -->

她写非洲的天空，==🟢最亮的一句==在第三章；==没有颜色的高亮==、~下划线~和~~删掉的话~~也照留。:pm-star: 这一段有图标。

![[念念不忘/2026-11-02 21:14]]

> [!NOTE]
> 这是注意，提到 #旅行 这个标签。

> [!TIP]
> 提示框的第二种。

> [!IMPORTANT]
> 重要的事。

> [!WARNING]
> 警告的话。

> [!CAUTION]-
> 小心，这一个是折起来的。

### 公式

质能方程 $E=mc^2$ 写在行内。

$$
\int_0^1 x^2\,dx = \frac{1}{3}
$$

```mermaid
graph TD
  A[#不是标签] --> B
```

* 可以折叠的一项<!-- {"fold":true} -->
  * 子项 #读书/笔记
* 第二项

![河边的照片](夜航西飞读后/图1.png)
[书摘附件](夜航西飞读后/书摘.pdf)
![](夜航西飞读后/图%202.png)

转义的 \[\[不是链接\]\] 和 a\|b；`#代码里的不算`；#a//b 不算；# 也不是标签。
网址里的 https://example.com/#anchor 不算标签。
"#;

/// 手写的最小 RTF：英文、`\'xx`（GBK 代码页 936）、`\uN`。
pub const RTF: &str = "{\\rtf1\\ansi\\ansicpg936\\deff0{\\fonttbl{\\f0\\fnil\\fcharset134 STSong;}}\n\\f0\\fs24 Hello RTF.\\par\n\\'d6\\'d0\\'ce\\'c4\\'b2\\'e2\\'ca\\'d4\\par\n\\u20013?\\u25991?\\'a1\\'a3\\par\n}\n";

fn text(
    name: &'static str,
    bytes: Vec<u8>,
    encoding: &'static str,
    by: DetectedBy,
    expect: &str,
) -> Sample {
    Sample {
        name,
        bytes,
        expect: Expect {
            format: Some(Format::Text),
            encoding: Some(encoding),
            by: Some(by),
            text: Some(expect.to_string()),
            ..Expect::default()
        },
    }
}

fn err(name: &'static str, bytes: Vec<u8>, kind: &'static str) -> Sample {
    Sample {
        name,
        bytes,
        expect: Expect {
            error: Some(kind),
            ..Expect::default()
        },
    }
}

fn utf16(s: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = vec![];
    let units = bom
        .then_some(0xFEFF_u16)
        .into_iter()
        .chain(s.encode_utf16());
    for u in units {
        out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    out
}

fn legacy(enc: &'static Enc, s: &str) -> Vec<u8> {
    let (bytes, _, unmappable) = enc.encode(s);
    assert!(!unmappable, "{} 编不了样本里的某个字", enc.name());
    bytes.into_owned()
}

/// 一行很长、没有换行的中文（网文常见），约 6000 字。
fn long_line() -> String {
    let mut s: String = (1..=200)
        .map(|i| format!("第{i}句话写的是河边的风景，风从北边吹过来。"))
        .collect();
    s.push('\n');
    s
}

/// 一行一段、没有空行的小说，约 3000 字。
fn novel() -> String {
    (1..=60)
        .map(|i| {
            format!("　　第{i}段：天色渐渐暗下来，街上的灯一盏一盏亮了，卖菜的人收起摊子往家走。\n")
        })
        .collect()
}

fn declared_xml_text() -> String {
    "<?xml version=\"1.0\" encoding=\"gb2312\"?>\n<rss><channel><title>镇上的新闻</title>\n<item>今年的雨来得早。</item></channel></rss>\n".to_string()
}

fn declared_xml() -> Vec<u8> {
    legacy(GBK, &declared_xml_text())
}

/// 二进制：ELF 文件头加一串夹着 0 的字节。
fn binary() -> Vec<u8> {
    let mut b = b"\x7fELF\x02\x01\x01\x00".to_vec();
    b.extend((0..2000u32).map(|i| if i % 3 == 0 { 0 } else { (i % 251) as u8 }));
    b
}

/// PNG 文件头加一串 0。
fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    b.extend(std::iter::repeat_n(0u8, 64));
    b
}

/// 不是 UTF-8、哪种编码都解不对：高位字节里夹一个 NUL（不到 1%，不算二进制）。
fn garbled() -> Vec<u8> {
    let mut b: Vec<u8> = (0..400u32).map(|i| 0x80 + ((i * 37) % 128) as u8).collect();
    b[200] = 0;
    b
}
