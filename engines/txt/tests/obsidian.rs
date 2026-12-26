//! Obsidian 的写法（`docs/design.md` §3.8）：读成单元、能找、能改，标题目录不受影响；代码、公式里的不认。

use std::path::PathBuf;

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output, ToolError};
use engine_txt::{Document, LinkKind, Options};
use serde_json::{Value, json};

fn doc(s: &str) -> Document {
    engine_txt::from_bytes(s.as_bytes(), Some("a.md"), &Options::default()).unwrap()
}

fn file(name: &str, bytes: &[u8]) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_str().unwrap().to_string()
}

fn call(tool: &str, args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_txt::tools::call(tool, &args, &host.ctx(&cancel))
}

/// （命中几处，各处的位置写法、原文）
fn find(path: &str, query: &str) -> Value {
    call("txt_find", json!({ "file": path, "query": query }))
        .unwrap()
        .data
}

fn total(path: &str, query: &str) -> u64 {
    find(path, query)["total"].as_u64().unwrap()
}

/// 改一处，交回新文件的字节；被拒时交回原因。
fn edit(path: &str, edit: Value) -> Result<Vec<u8>, String> {
    let out = call("txt_edit", json!({ "file": path, "edits": [edit] })).unwrap();
    match out.attachments.into_iter().next().map(|a| a.content) {
        Some(AttachmentContent::Bytes(b)) => Ok(b),
        _ => Err(out.data["rejected"][0]["why"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
    }
}

fn kind(d: &Document, i: usize) -> Value {
    serde_json::to_value(d.units[i].kind).unwrap()
}

const NOTE: &str = "\
# 读书

> [!abstract]- 摘要标题
> 正文甲。
> > [!todo]+ 里层标题
> > 里层正文。

> [!faq] 常见问题

> [!自定义] 别的种类

## 小节 %%改天再写%% ^h1

有==高亮一句==，见 [[河流#^abc]]。 ^abc

![[河流#长江|300]] 和 ![[图.png|300x200]]

- 第一项 %%行内注释%% ^li-1
- 第二项 #读书/小说

%%
# 旧标题
被注释的一段 #旧标签

还是注释里
%%

`%%代码里%% ^no1` 和 $a %% b ^2$

```
> [!note] 代码里
%%
# 不是标题
%% ^no2
```

| 书 |
| - |
| 河 |

^tbl
";

#[test]
fn callouts_have_their_kinds_and_nested_markers_leave_the_find_text() {
    let d = doc(NOTE);
    assert_eq!(
        kind(&d, 1),
        json!({ "kind": "callout", "callout": "abstract" })
    );
    assert_eq!(
        kind(&d, 2),
        json!({ "kind": "callout", "callout": "question" })
    );
    // 自定义的种类照旧是普通引用
    assert_eq!(kind(&d, 3), json!({ "kind": "quote" }));
    let path = file("obsidian-callouts.md", NOTE.as_bytes());
    for q in ["摘要标题", "里层标题", "里层正文", "常见问题"] {
        assert_eq!(total(&path, q), 1, "{q}");
    }
    assert_eq!(total(&path, "[!abstract]"), 0);
    assert_eq!(total(&path, "[!todo]"), 0);
    assert_eq!(total(&path, "[!自定义]"), 1);
    let new = edit(
        &path,
        json!({ "old": "> > 里层正文。", "new": "> > 改过。" }),
    )
    .unwrap();
    assert_eq!(new, NOTE.replace("里层正文。", "改过。").as_bytes());
}

#[test]
fn comments_are_findable_and_stay_out_of_the_outline_and_tags() {
    let d = doc(NOTE);
    let titles: Vec<&str> = d.outline.iter().map(|o| o.title.as_str()).collect();
    assert_eq!(titles, ["读书"]);
    let children: Vec<&str> = d.outline[0]
        .children
        .iter()
        .map(|o| o.title.as_str())
        .collect();
    assert_eq!(children, ["小节"]);
    assert_eq!(d.meta.tags, ["读书/小说"]);
    let path = file("obsidian-comments.md", NOTE.as_bytes());
    for q in [
        "行内注释",
        "第一项 行内注释",
        "被注释的一段",
        "还是注释里",
        "改天再写",
        "旧标题",
    ] {
        assert_eq!(total(&path, q), 1, "{q}");
    }
    // 代码、公式里的 %% 照原样
    assert_eq!(total(&path, "%%代码里%%"), 1);
    let new = edit(&path, json!({ "old": "%%行内注释%% ", "new": "" })).unwrap();
    assert_eq!(new, NOTE.replace("%%行内注释%% ", "").as_bytes());
    // 配不上对的不算注释
    let d = doc("占 50%% 的一半\n\n# 标题 #a\n\n又是 60%%\n");
    assert_eq!(d.outline[0].title, "标题 #a");
    assert_eq!(d.meta.tags, ["a"]);
}

#[test]
fn block_ids_go_to_the_unit_they_name() {
    let d = doc(NOTE);
    let ids: Vec<(String, String)> = d
        .units
        .iter()
        .flat_map(|u| {
            u.ids
                .iter()
                .map(|a| (a.id.clone(), u.text.chars().take(6).collect()))
        })
        .collect();
    let want = [
        ("^h1", "## 小节 "),
        ("^abc", "有==高亮一"),
        ("^li-1", "- 第一项 "),
        ("^tbl", "| 书 |\n"),
    ];
    assert_eq!(ids, want.map(|(a, b)| (a.to_string(), b.to_string())));
    let path = file("obsidian-ids.md", NOTE.as_bytes());
    assert_eq!(total(&path, "^li-1"), 1);
    let wiki = d
        .units
        .iter()
        .flat_map(|u| &u.links)
        .find(|l| l.kind == LinkKind::Wiki);
    assert_eq!(wiki.unwrap().target, "河流#^abc");
}

#[test]
fn embed_sizes_are_not_the_shown_text() {
    let d = doc(NOTE);
    let embeds: Vec<(&str, &str)> = d
        .units
        .iter()
        .flat_map(|u| &u.links)
        .filter(|l| l.kind == LinkKind::Embed)
        .map(|l| (l.target.as_str(), l.text.as_str()))
        .collect();
    assert_eq!(embeds, [("河流#长江", "河流#长江"), ("图.png", "图.png")]);
    let path = file("obsidian-embeds.md", NOTE.as_bytes());
    assert_eq!(total(&path, "河流#长江 和 图.png"), 1);
    assert_eq!(total(&path, "300"), 0);
}

const PROPS: &str = "---\ntitle: 河\ntags:\n  - 读书/地理\n  - \"长江\"\naliases: [大江, \"江, 河\"]\nauthor:\n- 甲\n- 乙\nrating: 5\ndone: false\nrelated: \"[[山]]\"\n---\n\n正文一段。\n";

#[test]
fn front_matter_lists_are_properties() {
    let d = doc(PROPS);
    let fields = serde_json::to_value(&d.meta.front_matter.as_ref().unwrap().fields).unwrap();
    assert_eq!(
        fields,
        json!([
            { "key": "title", "value": "河" },
            { "key": "tags", "value": "读书/地理, 长江", "items": ["读书/地理", "长江"] },
            { "key": "aliases", "value": "[大江, \"江, 河\"]", "items": ["大江", "江, 河"] },
            { "key": "author", "value": "甲, 乙", "items": ["甲", "乙"] },
            { "key": "rating", "value": "5" },
            { "key": "done", "value": "false" },
            { "key": "related", "value": "[[山]]" },
        ])
    );
    assert_eq!(d.meta.creators, ["甲", "乙"]);
    // 正文单元照旧
    assert_eq!(d.units.len(), 1);
}

#[test]
fn front_matter_can_be_found_read_and_edited() {
    let path = file("obsidian-props.md", PROPS.as_bytes());
    let found = find(&path, "读书/地理");
    assert_eq!(found["total"], 1);
    assert_eq!(
        found["hits"][0]["location"],
        json!({ "kind": "lines", "first": 4, "last": 4 })
    );
    let out = call("txt_read", json!({ "file": path, "lines": "3-5" })).unwrap();
    assert!(
        out.text
            .contains("〔第 3–5 行〕\ntags:\n  - 读书/地理\n  - \"长江\""),
        "{}",
        out.text
    );
    // 只指分隔线照旧报没有
    assert!(call("txt_read", json!({ "file": path, "lines": "1" })).is_err());
    let out = call(
        "txt_find",
        json!({ "file": path, "query": "rating", "lines": "1-12", "regex": true }),
    )
    .unwrap();
    assert_eq!(out.data["total"], 1);
    // 指到属性和后面的空行，不报范围错
    let out = call(
        "txt_find",
        json!({ "file": path, "query": "rating", "lines": "1-14" }),
    )
    .unwrap();
    assert_eq!(out.data["total"], 1);
    let key = found["hits"][0]["key"].clone();
    let new = edit(&path, json!({ "old": "长江", "new": "黄河", "key": key })).unwrap();
    assert_eq!(new, PROPS.replace("\"长江\"", "\"黄河\"").as_bytes());
}

#[test]
fn edit_by_key() {
    let src = "# 一\n\n河水涨了。\n\n## 二\n\n河水退了。\n河水清了。\n";
    let path = file("key.md", src.as_bytes());
    let found = find(&path, "退了");
    let key = found["hits"][0]["key"].clone();
    let new = edit(
        &path,
        json!({ "old": "河水", "new": "江水", "all": true, "key": key }),
    )
    .unwrap();
    assert_eq!(
        new,
        "# 一\n\n河水涨了。\n\n## 二\n\n江水退了。\n江水清了。\n".as_bytes()
    );
    // 和行号、标题路径对得上时取重叠处
    let new = edit(
        &path,
        json!({ "old": "河水", "new": "江水", "key": key, "lines": "8" }),
    )
    .unwrap();
    assert_eq!(
        new,
        "# 一\n\n河水涨了。\n\n## 二\n\n河水退了。\n江水清了。\n".as_bytes()
    );
    assert!(
        edit(
            &path,
            json!({ "old": "退", "new": "落", "key": key, "section": "二" })
        )
        .is_ok()
    );
    // 对不上
    let why = edit(
        &path,
        json!({ "old": "退", "new": "落", "key": key, "lines": "3" }),
    )
    .unwrap_err();
    assert!(why.contains("第 7–8 行") && why.contains("对不上"), "{why}");
    let why = edit(&path, json!({ "old": "涨", "new": "落", "key": key })).unwrap_err();
    assert!(why.contains("原文里没有"), "{why}");
    // 那一段的字改了，编号就找不到了
    let changed = file("key-changed.md", src.replace("清了", "浑了").as_bytes());
    let why = edit(&changed, json!({ "old": "退", "new": "落", "key": key })).unwrap_err();
    assert!(
        why.contains("没有 key 是") && why.contains("txt_find"),
        "{why}"
    );
    // 标题也有编号
    let out = call("txt_outline", json!({ "file": path })).unwrap();
    let heading = out.data["items"][0]["children"][0]["key"].clone();
    let new = edit(&path, json!({ "old": "二", "new": "贰", "key": heading })).unwrap();
    assert_eq!(new, src.replace("## 二", "## 贰").as_bytes());
}

#[test]
fn edit_by_key_in_repeats_long_lines_and_subtitles() {
    // 一样的两段靠后缀分开；GBK + CRLF 照原样
    let (src, _, _) = encoding_rs::GBK.encode("同样的话。\r\n\r\n别的。\r\n\r\n同样的话。\r\n");
    let path = file("key-twice.txt", &src);
    let out = call("txt_read", json!({ "file": path, "encoding": "gbk" })).unwrap();
    let second = out.data["keys"][2].clone();
    let new = edit(
        &path,
        json!({ "old": "同样", "new": "一样", "key": second }),
    )
    .unwrap();
    let (want, _, _) = encoding_rs::GBK.encode("同样的话。\r\n\r\n别的。\r\n\r\n一样的话。\r\n");
    assert_eq!(new, &want[..]);
    // 一行切成几块：只改那一块
    let line: String = (1..=600).map(|i| format!("第{i:03}句话。")).collect();
    let path = file("key-long.txt", line.as_bytes());
    let out = call("txt_read", json!({ "file": path })).unwrap();
    assert!(out.data["keys"].as_array().unwrap().len() > 1);
    let key = out.data["keys"][1].clone();
    let why = edit(&path, json!({ "old": "第001句", "new": "甲", "key": key })).unwrap_err();
    assert!(why.contains("原文里没有"), "{why}");
    let new = edit(&path, json!({ "old": "第500句", "new": "甲", "key": key })).unwrap();
    assert_eq!(new, line.replace("第500句", "甲").as_bytes());
    // 字幕
    let srt =
        "1\n00:00:01,000 --> 00:00:02,000\n好的\n\n2\n00:00:03,000 --> 00:00:04,000\n好的呀\n";
    let path = file("key.srt", srt.as_bytes());
    let out = call("txt_read", json!({ "file": path })).unwrap();
    let key = out.data["keys"][1].clone();
    let new = edit(&path, json!({ "old": "好的", "new": "行", "key": key })).unwrap();
    assert_eq!(new, srt.replace("好的呀", "行呀").as_bytes());
    assert!(
        edit(
            &path,
            json!({ "old": "好的", "new": "行", "key": key, "cues": "1" })
        )
        .is_err()
    );
}

// ---------- EPUB 封面 ----------

const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];
const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 9];

fn epub(metadata: &str, manifest: &str, guide: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let opf = format!(
        "<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\"><metadata><dc:title>书</dc:title>{metadata}</metadata>\
         <manifest><item id=\"c\" href=\"c.xhtml\" media-type=\"application/xhtml+xml\"/>{manifest}</manifest>\
         <spine><itemref idref=\"c\"/></spine>{guide}</package>"
    );
    let opf = if guide == "repeat-spine" {
        opf.replace(
            "</spine>",
            &format!("{}</spine>", "<itemref idref='long'/>".repeat(100)),
        )
    } else {
        opf
    };
    let container =
        "<container><rootfiles><rootfile full-path=\"OEBPS/b.opf\"/></rootfiles></container>";
    let mut all: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/b.opf", opf.as_bytes()),
        (
            "OEBPS/c.xhtml",
            "<html><body><p>正文</p></body></html>".as_bytes(),
        ),
    ];
    all.extend(files);
    for (name, bytes) in all {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// （名字，类型，字节）
type File = (String, String, Vec<u8>);

/// （结果文字，data.cover，附件）
fn cover(name: &str, book: &[u8], ask: bool) -> (String, Value, Option<File>) {
    let path = file(name, book);
    let out = call("txt_info", json!({ "file": path, "cover": ask })).unwrap();
    let attachment = out.attachments.into_iter().next().map(|a| {
        let AttachmentContent::Bytes(b) = a.content else {
            panic!("附件不是字节")
        };
        (a.filename, a.mime_type, b)
    });
    (out.text, out.data["cover"].clone(), attachment)
}

#[test]
fn epub3_cover_image_property() {
    let book = epub(
        "<meta name=\"cover\" content=\"old\"/>",
        "<item id=\"old\" href=\"o.png\" media-type=\"image/png\"/>\
         <item id=\"new\" href=\"i/n.jpg\" media-type=\"image/jpeg\" properties=\"cover-image\"/>",
        "",
        &[("OEBPS/o.png", PNG), ("OEBPS/i/n.jpg", JPEG)],
    );
    let (text, data, attachment) = cover("cover3.epub", &book, true);
    assert!(
        text.contains("封面：有（JPEG，8 字节），在附件里"),
        "{text}"
    );
    assert_eq!(
        data,
        json!({ "path": "OEBPS/i/n.jpg", "mime": "image/jpeg", "bytes": 8 })
    );
    assert_eq!(
        attachment.unwrap(),
        ("cover.jpg".into(), "image/jpeg".into(), JPEG.to_vec())
    );
    // 平时只说有没有、多大
    let (text, _, attachment) = cover("cover3.epub", &book, false);
    assert!(
        text.contains("封面：有（JPEG，8 字节）") && attachment.is_none(),
        "{text}"
    );
}

#[test]
fn epub2_meta_cover_and_guide_page() {
    let book = epub(
        "<meta name=\"cover\" content=\"old\"/>",
        "<item id=\"old\" href=\"o.png\" media-type=\"image/png\"/>",
        "",
        &[("OEBPS/o.png", PNG)],
    );
    let (_, data, attachment) = cover("cover2.epub", &book, true);
    assert_eq!(data["path"], "OEBPS/o.png");
    assert_eq!(attachment.unwrap().2, PNG);
    // meta 指的不是图时看 guide 的封面页：svg 里的 image
    let page = "<html><body><svg><image xlink:href=\"../i/g.png\"/></svg><img src=\"../o.jpg\"/></body></html>";
    let book = epub(
        "<meta name=\"cover\" content=\"c\"/>",
        "",
        "<guide><reference type=\"cover\" href=\"t/cover.xhtml#top\"/></guide>",
        &[
            ("OEBPS/t/cover.xhtml", page.as_bytes()),
            ("OEBPS/i/g.png", PNG),
            ("OEBPS/o.jpg", JPEG),
        ],
    );
    let (_, data, _) = cover("cover-guide.epub", &book, true);
    assert_eq!(data["path"], "OEBPS/i/g.png");
}

#[test]
fn guide_page_with_inline_svg_is_not_the_image() {
    let svg: &[u8] =
        b"<?xml version=\"1.0\"?><!-- a --><svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let page = "<?xml version=\"1.0\"?><!DOCTYPE html><html><body><svg><rect/></svg><img src=\"v.svg\"/></body></html>";
    let book = epub(
        "",
        "",
        "<guide><reference type=\"cover\" href=\"cover.htm\"/></guide>",
        &[("OEBPS/cover.htm", page.as_bytes()), ("OEBPS/v.svg", svg)],
    );
    let (text, _, attachment) = cover("cover-svg.epub", &book, true);
    assert!(text.contains("封面：有（SVG"), "{text}");
    assert_eq!(
        attachment.unwrap(),
        ("cover.svg".into(), "image/svg+xml".into(), svg.to_vec())
    );
}

#[test]
fn no_cover_and_too_big() {
    let book = epub("", "", "", &[]);
    let (text, data, attachment) = cover("cover-none.epub", &book, true);
    assert!(
        text.contains("封面：没有") && data.is_null() && attachment.is_none(),
        "{text}"
    );
    let mut big = JPEG.to_vec();
    big.resize(10 * 1024 * 1024 + 1, 0);
    let book = epub(
        "",
        "<item id=\"n\" href=\"n.jpg\" media-type=\"image/jpeg\" properties=\"cover-image\"/>",
        "",
        &[("OEBPS/n.jpg", &big)],
    );
    let (text, data, attachment) = cover("cover-big.epub", &book, true);
    assert!(
        text.contains("超过 10.0 MB，不附") && attachment.is_none(),
        "{text}"
    );
    assert_eq!(data["bytes"], big.len());
}

#[test]
fn body_key() {
    let path = file("same.md", b"---\ntitle: A\n---\n\ntitle: A\n");
    let key = call("txt_read", json!({"file":path})).unwrap().data["keys"][0].clone();
    let out = edit(&path, json!({"key":key,"old":"A","new":"B"})).unwrap();
    assert_eq!(out, b"---\ntitle: A\n---\n\ntitle: B\n");
}

#[test]
fn front_budget() {
    let path = file(
        "budget.md",
        format!("---\ntitle: {}\nb: c\n---\n", "中".repeat(393)).as_bytes(),
    );
    let mut args = json!({"file":path,"lines":"2-3","max_chars":200});
    let first = call("txt_read", args.clone()).unwrap();
    let next = first.next.unwrap();
    assert_eq!(next["column"], 201);
    args.as_object_mut()
        .unwrap()
        .extend(next.as_object().unwrap().clone());
    let second = call("txt_read", args.clone()).unwrap();
    assert!(second.text.contains(&"中".repeat(200)));
    let next = second.next.unwrap();
    assert_eq!(next["lines"], "3");
    args.as_object_mut()
        .unwrap()
        .extend(next.as_object().unwrap().clone());
    let third = call("txt_read", args).unwrap();
    assert!(third.next.is_none());
    assert!(third.text.contains("b: c"));
}

#[test]
fn large_guide() {
    let book = epub(
        "",
        "",
        "<guide><reference type='cover' href='big'/></guide>",
        &[("OEBPS/big", &[0; 4096])],
    );
    let opts = Options {
        max_bytes: 1024,
        ..Options::default()
    };
    assert!(engine_txt::epub_cover(&book, &opts).unwrap().is_none());
}

#[test]
fn spine_budget() {
    let b = epub(
        "",
        &format!("<item id='long' href='{}.html'/>", "z".repeat(512)),
        "repeat-spine",
        &[],
    );
    assert!(matches!(
        engine_txt::from_bytes(
            &b,
            Some("x.epub"),
            &Options {
                max_bytes: 8192,
                ..Default::default()
            }
        ),
        Err(engine_txt::Error::TooLarge { .. })
    ));
}
#[test]
fn merge_ranges() {
    for (name, body, range) in [
        (
            "long.md",
            format!("# 标题\n{}\n尾巴\n# 下一节", "甲".repeat(670)),
            json!({"section":"标题"}),
        ),
        (
            "long.srt",
            (1..=5)
                .map(|i| {
                    format!(
                        "{i}\n00:00:0{i},000 --> 00:00:0{},000\n{}\n\n",
                        i + 1,
                        "甲".repeat(170)
                    )
                })
                .collect::<String>()
                .replace(
                    "00:00:04,000 --> 00:00:05,000",
                    "00:09:04,000 --> 00:09:05,000",
                ),
            json!({"time":"00:00:01-00:00:06"}),
        ),
    ] {
        let mut args = json!({"file":file(name,body.as_bytes()),"max_chars":200});
        args.as_object_mut()
            .unwrap()
            .extend(range.as_object().unwrap().clone());
        let mut whole = args.clone();
        whole["max_chars"] = json!(5000);
        let full = call("txt_read", whole).unwrap();
        let mut count = 0;
        let mut rounds = 0;
        for _ in 0..8 {
            rounds += 1;
            let o = call("txt_read", args.clone()).unwrap();
            count += o.text.matches('甲').count();
            let Some(n) = o.next else { break };
            args.as_object_mut()
                .unwrap()
                .extend(n.as_object().unwrap().clone());
        }
        assert!(rounds >= 3);
        assert_eq!(count, full.text.matches('甲').count());
    }
}
