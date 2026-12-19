//! 自带的默认模板：深蓝的封面、章节、结束，白底的正文，十二个版式各配一页示例。
//!
//! 位置是 1280×720 的像素。母版写过的（页脚的位置、零边距、缩字）版式上不再写，改一处就够。
use crate::build::*;
use std::sync::OnceLock;

/// 默认模板的 .pptx 字节，每次都一样。
pub fn builtin() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(make)
}

const COLORS: [(&str, &str); 12] = [
    ("dk1", "1E2430"),
    ("lt1", "FFFFFF"),
    ("dk2", "14213D"),
    ("lt2", "EEF1F6"),
    ("accent1", "2455C3"),
    ("accent2", "F2A33A"),
    ("accent3", "1FA187"),
    ("accent4", "7B61D9"),
    ("accent5", "E0566F"),
    ("accent6", "8592A6"),
    ("hlink", "2455C3"),
    ("folHlink", "7B61D9"),
];
const MUTED: &str = "tx1:65+35";
const HAIR: &str = "tx1:15+85";
/// 深色底上的次要文字。
const SOFT: &str = "tx1:85";
/// 深色底的版式换一套颜色映射：`tx1` 在这里是白的，往上另加的字、第二级的字才看得见。
const DARK: &str = r#"<p:clrMapOvr><a:overrideClrMapping bg1="dk2" tx1="lt1" bg2="dk1" tx2="lt2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="accent2" folHlink="accent6"/></p:clrMapOvr>"#;
const PRESENTATION: &str = "ppt/presentation.xml";
const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
const NOTES_MASTER: &str = "ppt/notesMasters/notesMaster1.xml";

/// 主题色；`tx1:65+35` 是亮度乘 65% 再加 35%。
fn color(spec: &str) -> String {
    let (name, change) = spec.split_once(':').unwrap_or((spec, ""));
    let change: String = ["lumMod", "lumOff"]
        .iter()
        .zip(change.split('+').filter(|v| !v.is_empty()))
        .map(|(tag, v)| format!(r#"<a:{tag} val="{v}000"/>"#))
        .collect();
    format!(r#"<a:schemeClr val="{name}">{change}</a:schemeClr>"#)
}

fn fill(spec: &str) -> String {
    format!("<a:solidFill>{}</a:solidFill>", color(spec))
}

/// 一级文字的样子。没写的跟上一层走。
#[derive(Clone, Copy)]
struct Text {
    size: u32,
    color: &'static str,
    bold: Option<bool>,
    /// `a:lvl1pPr` 的 `algn`；空的是不写。
    align: &'static str,
    /// 行距，百分比；0 是不写。
    line: u32,
    before: u32,
    /// `mj` 是标题字体，`mn` 是正文字体。
    font: &'static str,
}
const fn text(size: u32, color: &'static str) -> Text {
    Text {
        size,
        color,
        bold: None,
        align: "",
        line: 0,
        before: 0,
        font: "",
    }
}

impl Text {
    fn bold(self, yes: bool) -> Self {
        Self {
            bold: Some(yes),
            ..self
        }
    }
    fn align(self, align: &'static str) -> Self {
        Self { align, ..self }
    }
    fn line(self, line: u32) -> Self {
        Self { line, ..self }
    }
    fn before(self, before: u32) -> Self {
        Self { before, ..self }
    }
    fn font(self, font: &'static str) -> Self {
        Self { font, ..self }
    }

    fn plain(self) -> String {
        self.level(1, 0, 0, "<a:buNone/>")
    }

    fn level(self, n: usize, left: i32, indent: i32, bullet: &str) -> String {
        let align = match self.align {
            "" => String::new(),
            v => format!(r#" algn="{v}""#),
        };
        let line = match self.line {
            0 => String::new(),
            v => format!(r#"<a:lnSpc><a:spcPct val="{v}000"/></a:lnSpc>"#),
        };
        let bold = self
            .bold
            .map_or(String::new(), |b| format!(r#" b="{}""#, u8::from(b)));
        let font = match self.font {
            "" => String::new(),
            f => format!(r#"<a:latin typeface="+{f}-lt"/><a:ea typeface="+{f}-ea"/>"#),
        };
        format!(
            r#"<a:lvl{n}pPr marL="{}" indent="{}"{align}>{line}<a:spcBef><a:spcPts val="{}"/></a:spcBef>{bullet}<a:defRPr sz="{}"{bold}>{}{font}</a:defRPr></a:lvl{n}pPr>"#,
            left * 9525,
            indent * 9525,
            self.before * 100,
            self.size * 100,
            fill(self.color),
        )
    }
}

/// 一行一段，行首一个 Tab 深一级。
fn paras(text: &str) -> String {
    text.lines()
        .map(|line| {
            let words = line.trim_start_matches('\t');
            let level = match line.len() - words.len() {
                0 => String::new(),
                n => format!(r#"<a:pPr lvl="{n}"/>"#),
            };
            format!("<a:p>{level}{}</a:p>", run(words))
        })
        .collect()
}

/// 母版、版式或示例页上的东西，编号从 2 起往下排。
#[derive(Default)]
struct Shapes {
    xml: String,
    count: u32,
    /// 占位符的名字和 `p:ph` 的属性：示例页按名字照抄。
    slots: Vec<(&'static str, &'static str)>,
}

impl Shapes {
    fn id(&mut self) -> u32 {
        self.count += 1;
        self.count + 1
    }

    /// `body` 是 `a:bodyPr` 的属性；`style` 是 `a:lstStyle` 里的。
    fn slot(
        &mut self,
        name: &'static str,
        ph: &'static str,
        rect: Option<Rect>,
        body: &str,
        style: &str,
        paragraphs: &str,
    ) {
        let mut shape = rect.map_or(String::new(), |r| transform("a:xfrm", r) + GEOM);
        if ph.contains(r#""pic""#) {
            shape.push_str(&fill("bg2"));
        }
        let id = self.id();
        self.xml.push_str(&format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {ph}/></p:nvPr></p:nvSpPr><p:spPr>{shape}</p:spPr><p:txBody><a:bodyPr{body}/><a:lstStyle>{style}</a:lstStyle>{paragraphs}</p:txBody></p:sp>"#
        ));
        self.slots.push((name, ph));
    }

    /// 有自己的位置和样子的占位符。
    fn put(
        &mut self,
        name: &'static str,
        ph: &'static str,
        rect: Rect,
        anchor: &str,
        style: Text,
        prompt: &str,
    ) {
        self.slot(name, ph, Some(rect), anchor, &style.plain(), &paras(prompt));
    }

    /// 横线或竖线；`width` 是粗细，EMU。
    fn line(&mut self, name: &str, rect: Rect, spec: &str, width: u32) {
        let id = self.id();
        self.xml.push_str(&format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr userDrawn="1"/></p:nvSpPr><p:spPr>{}<a:prstGeom prst="line"><a:avLst/></a:prstGeom><a:noFill/><a:ln w="{width}" cap="rnd">{}<a:round/></a:ln></p:spPr></p:sp>"#,
            transform("a:xfrm", rect),
            fill(spec)
        ));
    }

    /// 页脚和页码。示例页上页码写真的数，版式、母版上是 `‹#›`。
    fn foot(&mut self, places: Option<[Rect; 2]>, styles: [&str; 2], text: &str, number: &str) {
        let body = if styles[0].is_empty() {
            ""
        } else {
            r#" lIns="0" tIns="0" rIns="0" bIns="0" anchor="ctr""#
        };
        let footer = if text.is_empty() {
            r#"<a:p><a:endParaRPr lang="zh-CN"/></a:p>"#.into()
        } else {
            paras(text)
        };
        let number = format!(
            r#"<a:p><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:rPr lang="zh-CN"/><a:t>{number}</a:t></a:fld></a:p>"#
        );
        for (i, (name, ph, words)) in [
            ("页脚", r#"type="ftr" sz="quarter" idx="11""#, footer),
            ("页码", r#"type="sldNum" sz="quarter" idx="12""#, number),
        ]
        .into_iter()
        .enumerate()
        {
            self.slot(name, ph, places.map(|p| p[i]), body, styles[i], &words);
        }
    }
}

struct Layout {
    name: &'static str,
    kind: &'static str,
    dark: bool,
    shapes: Shapes,
}

const TITLE: &str = r#"type="title""#;
/// 没写种类：字、图表、表格、图片都能放。
const CONTENT: &str = r#"idx="1""#;
const BODY: &str = r#"type="body" idx="1""#;
const SMALL: &str = r#"type="body" sz="quarter" idx="13""#;
const NUMBER_PLACE: Rect = [1120, 664, 80, 24];
const TOP: &str = r#" anchor="t""#;
const MIDDLE: &str = r#" anchor="ctr""#;
const BOTTOM: &str = r#" anchor="b""#;

/// 十二个版式。写了位置、样式的是和母版不一样的。
#[rustfmt::skip]
fn layouts() -> Vec<Layout> {
    let mut all = vec![];
    let mut add = |name, kind, dark, draw: &dyn Fn(&mut Shapes)| {
        let mut shapes = Shapes::default();
        draw(&mut shapes);
        all.push(Layout { name, kind, dark, shapes });
    };
    let title = |s: &mut Shapes, words: &str| s.slot("标题", TITLE, None, "", "", &paras(words));
    let foot = |s: &mut Shapes| s.foot(None, ["", ""], "", "‹#›");

    add("封面", "title", true, &|s| {
        s.put("标题", r#"type="ctrTitle""#, [80, 220, 960, 168], "", text(46, "tx1").bold(true).line(108), "演示文稿的标题");
        s.put("副标题", r#"type="subTitle" idx="1""#, [80, 412, 960, 44], "", text(22, SOFT), "副标题");
        s.line("细线", [80, 560, 96, 0], "accent2", 38100);
        s.put("作者", SMALL, [80, 580, 960, 64], "", text(16, "tx1").line(130), "作者\n单位与日期");
    });
    add("目录", "", false, &|s| {
        title(s, "目录");
        let number = format!(r#"<a:buClr>{}</a:buClr><a:buFont typeface="+mj-lt"/><a:buAutoNum type="arabicPlain"/>"#, color("accent1"));
        let style = text(24, "tx1").bold(false).line(110).before(16).level(1, 48, -48, &number);
        s.slot("目录", BODY, Some([80, 180, 760, 440]), "", &style, &paras("一行一章"));
        foot(s);
    });
    add("章节", "secHead", true, &|s| {
        s.put("编号", SMALL, [80, 154, 400, 156], BOTTOM, text(88, "accent2").bold(true).line(100).font("mj"), "1");
        s.put("标题", TITLE, [80, 328, 960, 100], TOP, text(40, "tx1").bold(true).line(110), "章节标题");
        s.put("说明", BODY, [80, 440, 800, 100], "", text(20, SOFT).line(130), "这一章回答的问题");
    });
    add("标题和内容", "obj", false, &|s| {
        title(s, "一句话写出这一页的结论");
        s.slot("内容", CONTENT, None, "", "", &paras("正文\n\t第二级"));
        foot(s);
    });
    add("两栏", "twoObj", false, &|s| {
        title(s, "一句话写出这一页的结论");
        s.slot("左栏", r#"sz="half" idx="1""#, Some([80, 172, 536, 460]), "", "", &paras("左栏\n\t第二级"));
        s.slot("右栏", r#"sz="half" idx="2""#, Some([664, 172, 536, 460]), "", "", &paras("右栏\n\t第二级"));
        foot(s);
    });
    add("对比", "twoTxTwoObj", false, &|s| {
        title(s, "一句话写出两者的差别");
        let name = |color| text(22, color).bold(true);
        s.put("左小标题", r#"type="body" sz="quarter" idx="1""#, [80, 172, 536, 44], BOTTOM, name("accent1"), "左边的名字");
        s.line("左细线", [80, 226, 536, 0], "accent1", 14287);
        s.slot("左内容", r#"sz="quarter" idx="2""#, Some([80, 242, 536, 390]), "", "", &paras("要点"));
        // 橙色的字在白底上看不清：右边只有线用橙色。
        s.put("右小标题", r#"type="body" sz="quarter" idx="3""#, [664, 172, 536, 44], BOTTOM, name("tx2"), "右边的名字");
        s.line("右细线", [664, 226, 536, 0], "accent2", 14287);
        s.slot("右内容", r#"sz="quarter" idx="4""#, Some([664, 242, 536, 390]), "", "", &paras("要点"));
        foot(s);
    });
    add("图文", "picTx", false, &|s| {
        s.put("图片", r#"type="pic" idx="1""#, [0, 0, 600, 720], "", text(14, MUTED).align("ctr"), "图片");
        s.put("标题", TITLE, [656, 120, 544, 120], "", text(30, "tx2").bold(true).line(110), "图说明了什么");
        s.put("正文", r#"type="body" sz="half" idx="2""#, [656, 264, 544, 300], "", text(20, "tx1").line(135).before(8), "解释这张图");
        s.put("来源", SMALL, [656, 588, 544, 32], BOTTOM, text(12, MUTED), "图片来源");
        s.foot(Some([[656, 664, 400, 24], NUMBER_PLACE]), ["", ""], "", "‹#›");
    });
    add("图表", "", false, &|s| {
        title(s, "一句话写出数据说明了什么");
        s.slot("图表", CONTENT, Some([80, 172, 740, 424]), "", "", &paras("图表或表格"));
        s.put("解读", r#"type="body" sz="quarter" idx="2""#, [868, 172, 332, 424], "", text(18, "tx1").line(140).before(10), "怎么读这张图");
        s.put("来源", SMALL, [80, 608, 1120, 28], BOTTOM, text(12, MUTED), "数据来源与说明");
        foot(s);
    });
    add("仅标题", "titleOnly", false, &|s| {
        title(s, "一句话写出这一页的结论");
        foot(s);
    });
    add("大数字", "", false, &|s| {
        s.put("数字", BODY, [80, 162, 1120, 208], BOTTOM, text(120, "accent1").bold(true).line(100).font("mj"), "42%");
        s.slot("标题", TITLE, Some([80, 392, 960, 70]), TOP, "", &paras("这个数说明了什么"));
        s.put("说明", SMALL, [80, 474, 960, 90], "", text(18, MUTED).line(130), "口径、来源");
        foot(s);
    });
    add("引文", "", false, &|s| {
        s.line("引文竖线", [80, 200, 0, 260], "accent1", 38100);
        s.put("引文", BODY, [128, 190, 960, 280], MIDDLE, text(32, "tx1").bold(false).line(140).font("mj"), "引用的原话");
        s.put("出处", SMALL, [128, 490, 960, 40], "", text(16, MUTED), "作者，《书名》，页码");
        foot(s);
    });
    add("结束", "", true, &|s| {
        s.put("标题", TITLE, [80, 260, 960, 110], "", text(46, "tx1").bold(true), "谢谢");
        s.put("联系方式", BODY, [80, 392, 800, 110], "", text(18, SOFT).line(140), "邮箱或主页");
    });
    all
}

/// 示例页，照版式的先后：用途（备注），和每个占位符里的字。
const PAGES: [(&str, &[(&str, &str)]); 12] = [
    (
        "全篇第一页。标题最多两行；作者、单位、日期写在「作者」里，一行一样。",
        &[
            ("标题", "潮间带沉积物的年度观测"),
            ("副标题", "示例内容，数字都是编的"),
            ("作者", "示例作者\n示例单位 · 2026 年 12 月"),
        ],
    ),
    (
        "三到六章时放在封面后面。一行一章，编号自动出，不要自己写序号。",
        &[
            ("标题", "目录"),
            ("目录", "为什么要测\n怎么测的\n看到了什么\n接下来做什么"),
        ],
    ),
    (
        "换章时用。编号只写一个数字，说明写这一章回答什么问题，最多两行。",
        &[
            ("编号", "1"),
            ("标题", "为什么要测"),
            ("说明", "潮滩每年在变，我们只有零散的记录"),
        ],
    ),
    (
        "讲一个论点，用得最多。标题写结论，不写话题；要点三到五条，多了就拆页。",
        &[
            ("标题", "三个站点的沉积速率都在变慢"),
            (
                "内容",
                "上游来沙减少了约三成\n\t水库蓄水以后最明显\n\t汛期的补给也变短了\n风浪把表层重新搅起来\n互花米草清理以后，滩面还没稳定",
            ),
        ],
    ),
    (
        "两组并列、不分高下的内容。要比较两种做法，用「对比」。",
        &[
            ("标题", "野外和室内各测一半"),
            (
                "左栏",
                "野外\n\t三个潮位各五个样方\n\t每季一次\n\t同步记录水温和盐度",
            ),
            (
                "右栏",
                "室内\n\t分层称重\n\t粒度和有机碳\n\t重复样留一份冷冻",
            ),
        ],
    ),
    (
        "比较两种做法，或前后的变化。小标题只写名字，两边的要点照同样的顺序排。",
        &[
            ("标题", "标志桩省事，激光扫得细"),
            ("左小标题", "标志桩"),
            ("左内容", "一个人就能量\n只有几个点\n容易被水流带歪"),
            ("右小标题", "激光扫描"),
            ("右内容", "整片滩面都有\n要等退潮的两小时\n设备贵"),
        ],
    ),
    (
        "一张照片或插图，加几句解释。图会裁成竖的、铺满左边；截图、横图要看全，用「图表」。",
        &[
            ("标题", "滩面上的纹路就是水的方向"),
            (
                "正文",
                "波纹的陡坡朝向落潮的方向，拍一张照片就能判断主流向。",
            ),
            ("来源", "图：示例"),
        ],
    ),
    (
        "一张图表或表格，加解读。「来源」写单位和出处；列很多的表用「仅标题」铺满整页。",
        &[
            ("标题", "低潮位沉积最快，也最不稳定"),
            ("解读", "低潮位春天是秋天的两倍。\n高潮位两季几乎没有差别。"),
            ("来源", "单位：厘米/年。示例数据。"),
        ],
    ),
    (
        "自己摆大表格、示意图、流程图。只有几句话时用「标题和内容」，不要用它。",
        &[("标题", "三个站点的基本情况")],
    ),
    (
        "全篇最要紧的一个数。「数字」连单位不超过六个字，口径和来源写进「说明」。",
        &[
            ("数字", "−31%"),
            ("标题", "十年里上游来沙少了三成"),
            ("说明", "按年均输沙量算，示例数据"),
        ],
    ),
    (
        "引一段原话，三行以内；出处写全作者、书名、页码。自己的结论不要放这里。",
        &[
            ("引文", "滩涂不是空地，是还没长好的陆地。"),
            ("出处", "示例作者，《潮间带笔记》，第 42 页"),
        ],
    ),
    (
        "最后一页，致谢和联系方式。要留问题讨论，用「标题和内容」。",
        &[("标题", "谢谢"), ("联系方式", "example@example.org")],
    ),
];

/// 没有竖线的表：表头下一道主色，行间细线，第一列靠左、数字靠右。
fn table(id: u32, ph: &str, [x, y]: [i32; 2], widths: &[i32], rows: &[&[&str]]) -> String {
    const ROW: i32 = 56;
    let line = |tag: &str, spec: &str, width: u32| {
        let fill = if width == 0 {
            "<a:noFill/>".into()
        } else {
            fill(spec)
        };
        format!(r#"<a:{tag} w="{width}">{fill}</a:{tag}>"#)
    };
    let cell = |row: usize, col: usize, text: &str| {
        let align = if col == 0 { "l" } else { "r" };
        let (b, text_color, below) = if row == 0 {
            (1, "tx2", line("lnB", "accent1", 19050))
        } else {
            (0, "tx1", line("lnB", HAIR, 9525))
        };
        format!(
            r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn="{align}"/><a:r><a:rPr lang="zh-CN" sz="1800" b="{b}">{}</a:rPr><a:t>{}</a:t></a:r></a:p></a:txBody><a:tcPr marL="95250" marR="95250" marT="57150" marB="57150" anchor="ctr">{}{}{}{below}<a:noFill/></a:tcPr></a:tc>"#,
            fill(text_color),
            esc(text),
            line("lnL", "", 0),
            line("lnR", "", 0),
            line("lnT", "", 0),
        )
    };
    let grid: String = widths
        .iter()
        .map(|w| format!(r#"<a:gridCol w="{}"/>"#, w * 9525))
        .collect();
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            let cells: String = row.iter().enumerate().map(|(c, t)| cell(r, c, t)).collect();
            format!(r#"<a:tr h="{}">{cells}</a:tr>"#, ROW * 9525)
        })
        .collect();
    let place = [x, y, widths.iter().sum(), ROW * rows.len() as i32];
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="表格"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr>{ph}</p:nvPr></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1"/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        transform("p:xfrm", place)
    )
}

/// 沙纹：缓坡慢慢变深、陡坡很快变回来。只用整数算，哪台机器上都一样。
fn ripples() -> Vec<u8> {
    const SIZE: [u32; 2] = [120, 144];
    let wave = |at: i32, half: i32| {
        let t = at.rem_euclid(half);
        let bump = 400 * t * (half - t) / (half * half);
        if at.div_euclid(half) % 2 == 0 {
            bump
        } else {
            -bump
        }
    };
    let shade = |x: i32, y: i32| {
        let at = y * 100 + wave(x + y / 4, 52) * 5 + wave(x * 2 - y, 74) * 2;
        match at.rem_euclid(2400) {
            t @ 0..1900 => t * 15 / 1900,
            t => (2400 - t) * 15 / 500,
        }
    };
    let mix = |light: i32, deep: i32, n: i32| (light + (deep - light) * n / 15) as u8;
    let palette: Vec<[u8; 3]> = (0..16)
        .map(|n| [mix(0xE3, 0x24, n), mix(0xEA, 0x55, n), mix(0xF8, 0xC3, n)])
        .collect();
    let mut rows = vec![];
    for y in 0..SIZE[1] as i32 {
        rows.push(0);
        for x in (0..SIZE[0] as i32).step_by(2) {
            rows.push((shade(x, y) << 4 | shade(x + 1, y)) as u8);
        }
    }
    png(SIZE, [4, 3], &palette, &rows)
}

fn theme(name: &str) -> String {
    let colors: String = COLORS
        .iter()
        .map(|(k, v)| format!(r#"<a:{k}><a:srgbClr val="{v}"/></a:{k}>"#))
        .collect();
    let font = r#"<a:latin typeface="Arial"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface=""/><a:font script="Hans" typeface="Microsoft YaHei"/>"#;
    let fills = fill("phClr").repeat(3);
    let lines: String = [9525, 15875, 25400]
        .iter()
        .map(|w| {
            format!(
                r#"<a:ln w="{w}">{}<a:prstDash val="solid"/></a:ln>"#,
                fill("phClr")
            )
        })
        .collect();
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        r#"<a:theme xmlns:a="{A}" name="{name}"><a:themeElements><a:clrScheme name="{name}">{colors}</a:clrScheme><a:fontScheme name="{name}"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="{name}"><a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst><a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#
    )
}

fn background(spec: &str) -> String {
    format!("<p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg>", fill(spec))
}

/// 母版没写样式的字（文本框、表格）：一到九级都是 18 磅、正文字体。
fn other_levels() -> String {
    let style = text(18, "tx1").font("mn");
    (1..=9)
        .map(|n| style.level(n, 48 * (n as i32 - 1), 0, ""))
        .collect()
}

fn write_master(pkg: &mut Package, layouts: usize) {
    const FLAT: &str = r#" lIns="0" tIns="0" rIns="0" bIns="0""#;
    let mut s = Shapes::default();
    s.slot(
        "标题",
        TITLE,
        Some([80, 72, 1120, 72]),
        &format!(r#"{FLAT} anchor="b""#),
        "",
        &paras("单击编辑标题"),
    );
    s.slot(
        "正文",
        r#"type="body" idx="1""#,
        Some([80, 172, 1120, 460]),
        FLAT,
        "",
        &paras("正文\n\t第二级\n\t\t第三级"),
    );
    // 装不下就缩字，版式都跟着这里。
    s.xml = s
        .xml
        .replace("/><a:lstStyle>", "><a:normAutofit/></a:bodyPr><a:lstStyle>");
    let small = text(11, MUTED);
    s.foot(
        Some([[80, 664, 700, 24], NUMBER_PLACE]),
        [&small.plain(), &small.align("r").plain()],
        "",
        "‹#›",
    );
    let mut ids = String::new();
    for n in 1..=layouts {
        ids.push_str(&format!(
            r#"<p:sldLayoutId id="{}" r:id="rId{n}"/>"#,
            2147483648u64 + n as u64
        ));
        let target = format!("../slideLayouts/slideLayout{n}.xml");
        pkg.rel(MASTER, &format!("rId{n}"), "slideLayout", &target);
    }
    pkg.rel(MASTER, "theme", "theme", "../theme/theme1.xml");
    let title = text(30, "tx2").bold(true).line(100).font("mj");
    let body: String = (1..=9)
        .map(|n| {
            let deep = n.min(3) - 1;
            let bullet = format!(
                r#"<a:buClr>{}</a:buClr><a:buFont typeface="Arial"/><a:buChar char="{}"/>"#,
                color("accent1"),
                ["•", "–", "·"][deep]
            );
            let before = if n == 1 { 8 } else { 4 };
            let style = text([20, 18, 16][deep], "tx1")
                .bold(false)
                .line(125)
                .before(before)
                .font("mn");
            style.level(n, 22 * n as i32, -22, &bullet)
        })
        .collect();
    let inner = format!(
        r#"<p:cSld name="默认">{}{}</p:cSld><p:clrMap {MAP}/><p:sldLayoutIdLst>{ids}</p:sldLayoutIdLst><p:txStyles><p:titleStyle>{}</p:titleStyle><p:bodyStyle>{body}</p:bodyStyle><p:otherStyle>{}</p:otherStyle></p:txStyles>"#,
        background("bg1"),
        tree(&s.xml),
        title.plain(),
        other_levels(),
    );
    pkg.ppt(
        MASTER,
        "slideMaster",
        root("sldMaster", r#" preserve="1""#, &inner),
    );
}

fn write_layout(pkg: &mut Package, n: usize, layout: &Layout) {
    let path = format!("ppt/slideLayouts/slideLayout{n}.xml");
    let kind = match layout.kind {
        "" => r#" userDrawn="1""#.into(),
        kind => format!(r#" type="{kind}""#),
    };
    let (back, map) = if layout.dark {
        (background("bg1"), DARK)
    } else {
        (String::new(), OVR)
    };
    let inner = format!(
        r#"<p:cSld name="{}">{back}{}</p:cSld>{map}"#,
        layout.name,
        tree(&layout.shapes.xml)
    );
    let attrs = format!(r#"{kind} preserve="1""#);
    pkg.ppt(&path, "slideLayout", root("sldLayout", &attrs, &inner));
    pkg.rel(
        &path,
        "rId1",
        "slideMaster",
        "../slideMasters/slideMaster1.xml",
    );
}

fn write_page(pkg: &mut Package, n: usize, layout: &Layout) {
    let (purpose, texts) = PAGES[n - 1];
    let path = format!("ppt/slides/slide{n}.xml");
    let mut s = Shapes::default();
    for (name, text) in texts {
        let (name, ph) = layout.shapes.slots.iter().find(|(k, _)| k == name).unwrap();
        s.slot(name, ph, None, "", "", &paras(text));
    }
    match layout.name {
        "图文" => {
            let id = s.id();
            s.xml.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="图片" descr="滩面上一道道蓝色的沙纹，缓坡和陡坡相间"/><p:cNvPicPr><a:picLocks noGrp="1" noChangeAspect="1"/></p:cNvPicPr><p:nvPr><p:ph type="pic" idx="1"/></p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="image"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr/></p:pic>"#));
            pkg.rel(&path, "image", "image", "../media/ripples.png");
        }
        "图表" => {
            let rows: [&[&str]; 4] = [
                &["潮位", "春", "秋"],
                &["低潮位", "4.2", "2.1"],
                &["中潮位", "3.6", "2.4"],
                &["高潮位", "1.9", "2.2"],
            ];
            let ph = format!("<p:ph {CONTENT}/>");
            let xml = table(s.id(), &ph, [80, 172], &[300, 220, 220], &rows);
            s.xml.push_str(&xml);
        }
        "仅标题" => {
            let rows: [&[&str]; 4] = [
                &["站点", "样方数", "速率（厘米/年）", "有机碳（%）"],
                &["北滩", "15", "3.2", "1.8"],
                &["中滩", "15", "2.9", "2.1"],
                &["南滩", "12", "1.7", "1.2"],
            ];
            let xml = table(s.id(), "", [80, 190], &[340, 220, 290, 270], &rows);
            s.xml.push_str(&xml);
        }
        _ => {}
    }
    if layout.shapes.slots.iter().any(|(name, _)| *name == "页脚") {
        s.foot(None, ["", ""], "海岸观测年度汇报", &n.to_string());
    }
    let inner = format!("<p:cSld>{}</p:cSld>{OVR}", tree(&s.xml));
    pkg.ppt(&path, "slide", root("sld", "", &inner));
    let target = format!("../slideLayouts/slideLayout{n}.xml");
    pkg.rel(&path, "rId1", "slideLayout", &target);
    let target = format!("../notesSlides/notesSlide{n}.xml");
    pkg.rel(&path, "rId2", "notesSlide", &target);
    let target = format!("slides/slide{n}.xml");
    pkg.rel(PRESENTATION, &format!("slide{n}"), "slide", &target);

    let path = format!("ppt/notesSlides/notesSlide{n}.xml");
    let inner = format!(
        r#"<p:cSld>{}</p:cSld>{OVR}"#,
        tree(&format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片图像"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
            paras(&format!("用途：{purpose}"))
        ))
    );
    pkg.ppt(&path, "notesSlide", root("notes", "", &inner));
    pkg.rel(
        &path,
        "rId1",
        "notesMaster",
        "../notesMasters/notesMaster1.xml",
    );
    pkg.rel(&path, "rId2", "slide", &format!("../slides/slide{n}.xml"));
}

fn write_notes_master(pkg: &mut Package) {
    let shapes = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片图像"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>{}{GEOM}<a:noFill/><a:ln w="12700">{}</a:ln></p:spPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr><p:spPr>{}{GEOM}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
        transform("a:xfrm", [72, 120, 576, 324]),
        fill("tx1"),
        transform("a:xfrm", [72, 462, 576, 378]),
        paras("备注"),
    );
    let style = text(12, "tx1").font("mn");
    let inner = format!(
        "<p:cSld>{}{}</p:cSld><p:clrMap {MAP}/><p:notesStyle>{}</p:notesStyle>",
        background("bg1"),
        tree(&shapes),
        style.level(1, 0, 0, "")
    );
    pkg.ppt(NOTES_MASTER, "notesMaster", root("notesMaster", "", &inner));
    // 和幻灯片母版共用一份主题，PowerPoint 要修复才打得开。
    pkg.rel(NOTES_MASTER, "rId1", "theme", "../theme/theme2.xml");
}

fn make() -> Vec<u8> {
    let mut pkg = Package::default();
    let layouts = layouts();
    write_master(&mut pkg, layouts.len());
    write_notes_master(&mut pkg);
    for (n, name) in [(1, "默认"), (2, "默认备注")] {
        let path = format!("ppt/theme/theme{n}.xml");
        pkg.xml(&path, &format!("{CT}.theme+xml"), theme(name));
    }
    let mut slides = String::new();
    for (i, layout) in layouts.iter().enumerate() {
        let n = i + 1;
        write_layout(&mut pkg, n, layout);
        write_page(&mut pkg, n, layout);
        slides.push_str(&format!(r#"<p:sldId id="{}" r:id="slide{n}"/>"#, 255 + n));
    }
    pkg.binary("ppt/media/ripples.png", "image/png", ripples());
    let inner = format!(
        r#"<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="master"/></p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id="notes"/></p:notesMasterIdLst><p:sldIdLst>{slides}</p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/><p:defaultTextStyle>{}</p:defaultTextStyle>"#,
        other_levels()
    );
    pkg.ppt(
        PRESENTATION,
        "presentation.main",
        root("presentation", "", &inner),
    );
    pkg.ppt(
        "ppt/presProps.xml",
        "presProps",
        root("presentationPr", "", ""),
    );
    pkg.ppt("ppt/viewProps.xml", "viewProps", root("viewPr", "", ""));
    pkg.ppt(
        "ppt/tableStyles.xml",
        "tableStyles",
        format!(r#"<a:tblStyleLst xmlns:a="{A}" def="{TABLE_STYLE}"/>"#),
    );
    for (id, kind, target) in [
        ("master", "slideMaster", "slideMasters/slideMaster1.xml"),
        ("notes", "notesMaster", "notesMasters/notesMaster1.xml"),
        ("theme", "theme", "theme/theme1.xml"),
        ("props", "presProps", "presProps.xml"),
        ("view", "viewProps", "viewProps.xml"),
        ("tables", "tableStyles", "tableStyles.xml"),
    ] {
        pkg.rel(PRESENTATION, id, kind, target);
    }
    pkg.xml(
        "docProps/core.xml",
        "application/vnd.openxmlformats-package.core-properties+xml",
        format!(
            r#"<cp:coreProperties xmlns:cp="{PKG}/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>默认模板</dc:title></cp:coreProperties>"#
        ),
    );
    pkg.xml(
        "docProps/app.xml",
        &format!("{CT}.extended-properties+xml"),
        format!(
            r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>engine-ppt</Application><Slides>{}</Slides></Properties>"#,
            layouts.len()
        ),
    );
    pkg.rel("", "rId1", "officeDocument", PRESENTATION);
    let kind = format!("{PKG}/relationships/metadata/core-properties");
    pkg.rel("", "rId2", &kind, "docProps/core.xml");
    pkg.rel("", "rId3", "extended-properties", "docProps/app.xml");
    pkg.finish(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// 模板变了，照它生成的每一份稿子都跟着变：有意改的才换这个摘要。
    #[test]
    fn bytes_are_fixed() {
        assert_eq!(make(), make());
        let sum: String = Sha256::digest(builtin())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            sum,
            "dd9ede289cfd0dcfc34d5d2c5993e94d53238a2b07304fec817a32a10b611f30"
        );
    }
}
