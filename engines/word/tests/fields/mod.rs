//! 测试共用：从部件的 XML 里取出每个域和内容控件的原文，改前改后逐字节比（引文、交叉引用这类不能动的几处）

use regex::Regex;

/// 部件里每个最外层的复杂域（begin 所在的 run 到配对的 end 所在的 run，run 带不带属性、格式都认，域里套域算一个）、
/// 每个 `fldSimple` 和每个内容控件的原文
pub fn fields_and_controls(xml: &str) -> Vec<String> {
    let run = Regex::new(r"(?s)<w:r(?:\s[^>]*)?>.*?</w:r>").unwrap();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for m in run.find_iter(xml) {
        let r = m.as_str();
        if r.contains(r#"w:fldCharType="begin""#) {
            if depth == 0 {
                start = m.start();
            }
            depth += 1;
        }
        if r.contains(r#"w:fldCharType="end""#) && depth > 0 {
            depth -= 1;
            if depth == 0 {
                out.push(xml[start..m.end()].to_string());
            }
        }
    }
    let simple = Regex::new(r"(?s)<w:fldSimple\s[^>]*?(?:/>|>.*?</w:fldSimple>)").unwrap();
    let sdt = Regex::new(r"(?s)<w:sdt(?:\s[^>]*)?>.*?</w:sdt>").unwrap();
    out.extend(simple.find_iter(xml).map(|m| m.as_str().to_string()));
    out.extend(sdt.find_iter(xml).map(|m| m.as_str().to_string()));
    out
}
