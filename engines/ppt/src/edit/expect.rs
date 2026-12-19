//! `expect`：调用方抄的和文件里现在的是不是同一处。
use crate::{
    model::{SpanKind, TextBody},
    read::render,
};

/// 抄的是这段字的开头，或者（给了 `name`）元素的名字。只比字：空白压成一个、去头尾；`ppt_read` 显示时加的
/// 转义、粗体记号、链接后缀，抄没抄都算。空文本框可抄空；没有文字容器的元素只认名字。
pub(super) fn agrees(expect: &str, name: Option<&str>, body: Option<&TextBody>) -> bool {
    if name.is_some_and(|n| !n.trim().is_empty() && squeeze(n) == squeeze(expect)) {
        return true;
    }
    if body.is_none() && name.is_some() {
        return false;
    }
    let shown: Vec<String> = body.iter().flat_map(|b| shown(b)).collect();
    if shown.iter().all(String::is_empty) {
        return ["", "（空）"].contains(&squeeze(expect).as_str());
    }
    starts(expect, &shown)
}

/// 图表标题是缓存里的字，没有 TextBody；照普通文字的抄法认开头。
pub(super) fn plain_prefix(expect: &str, text: &str) -> bool {
    starts(expect, &[squeeze(text)])
}

fn starts(expect: &str, shown: &[String]) -> bool {
    copied(expect)
        .iter()
        .any(|e| !e.is_empty() && shown.iter().any(|s| s.starts_with(e)))
}

/// 文件里的字可能被抄成的几种样子：照显示的、不带链接后缀的、照存着的。
fn shown(body: &TextBody) -> Vec<String> {
    let mut plain = body.clone();
    let spans = |body: &mut TextBody, f: &dyn Fn(&mut crate::model::Span)| {
        let paras = body.paras.iter_mut();
        paras.flat_map(|p| &mut p.spans).for_each(f);
    };
    spans(&mut plain, &|s| s.link = None);
    let bare = render::body(&plain);
    spans(&mut plain, &|s| {
        if let SpanKind::Field(_) = s.what {
            s.what = SpanKind::Text;
        }
    });
    [render::body(body), bare, render::body(&plain)]
        .iter()
        .map(|s| squeeze(s))
        .collect()
}

/// 抄来的字可能原来是什么。
fn copied(expect: &str) -> Vec<String> {
    let lines: Vec<_> = expect.trim().lines().map(render::unescape_line).collect();
    let text = lines.join("\n").replace("<\\/file-text", "</file-text");
    let cell = text.replace("<br>", "\n").replace("\\|", "|");
    let mut out = vec![text, cell];
    for (from, to) in [("**", ""), ("备注：", "")] {
        let more: Vec<_> = out
            .iter()
            .map(|s| s.replacen(from, to, usize::MAX))
            .collect();
        out.extend(more);
    }
    let cut: Vec<_> = out
        .iter()
        .filter_map(|s| s.strip_suffix('…').or_else(|| s.strip_suffix("...")))
        .map(str::to_owned)
        .collect();
    out.extend(cut);
    out.iter().map(|s| squeeze(s)).collect()
}

/// 空段显示成「（空段）」，抄不抄都行。
fn squeeze(s: &str) -> String {
    s.replace("（空段）", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::agrees;

    #[test]
    fn copied_from_the_start() {
        let bytes = crate::samples::report();
        let doc = crate::Document::open(bytes, &crate::Open::default()).unwrap();
        let pages = &doc.deck().pages;
        let body = |page: usize, i: usize| pages[page - 1].elements[i].text.as_ref();
        for (expect, page, i, want) in [
            ("潮滩", 4, 0, true),
            (" 潮滩过程 ", 4, 0, true),
            ("**潮滩**过程", 4, 0, true),
            ("潮滩过…", 4, 0, true),
            ("过程", 4, 0, false),
            ("", 4, 0, false),
            ("（空段）", 4, 0, false),
            ("潮汐决定暴露时间\n  水动力", 3, 1, true),
            ("潮汐决定暴露时间 水动力", 3, 1, true),
            ("调查网站（→ https://example.org/tides）\n返回", 10, 1, true),
            ("调查网站 返回", 10, 1, true),
            ("‹页码›", 12, 1, true),
            ("", 11, 2, true),
            ("（空）", 11, 2, true),
            ("有字", 11, 2, false),
        ] {
            assert_eq!(agrees(expect, None, body(page, i)), want, "{expect}");
        }
        // 元素名只有说了能认才认。
        assert!(!agrees("标题", None, body(4, 0)));
        assert!(agrees("标题", Some("标题"), body(4, 0)));
        assert!(agrees("潮滩", Some("标题"), body(4, 0)));
        assert!(agrees("统计图", Some("统计图"), None));
        assert!(!agrees("", Some("统计图"), body(4, 0)));
    }
}
