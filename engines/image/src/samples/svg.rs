//! SVG 生成样本。
pub(super) fn generate() -> Vec<(String, Vec<u8>)> {
    let diagram = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 160">
  <defs><linearGradient id="box"><stop stop-color="#def"/><stop offset="1" stop-color="#69a"/></linearGradient></defs>
  <text x="12" y="38" font-family="PingFang SC, sans-serif" font-size="20">流程图：读取 → 整理</text>
  <rect x="16" y="66" width="112" height="68" rx="8" fill="url(#box)"/>
  <path d="M132 100 H185 M174 90 L185 100 L174 110" stroke="#345" stroke-width="3" fill="none"/>
  <rect x="192" y="66" width="112" height="68" rx="8" fill="url(#box)"/>
</svg>"##;
    let script = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" onload="void(0)">
  <script>void(0)</script>
  <style>@import "https://example.com/style.css";</style>
  <foreignObject x="0" y="0" width="10" height="10"/>
  <image href="https://example.com/x.png" x="10" y="10" width="20" height="20"/>
  <image href="text.png" x="40" y="10" width="20" height="20"/>
  <rect x="0" y="70" width="100" height="30" fill="red"/>
</svg>"#;
    let entity = r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><text>&x;</text></svg>"#;
    let laughs = {
        let mut s = String::from("<!DOCTYPE svg [<!ENTITY a '笑'>");
        for n in 0..9 {
            let prev = if n == 0 {
                "a".to_string()
            } else {
                format!("a{}", n - 1)
            };
            s += &format!("<!ENTITY a{n} '{}'>", format!("&{prev};").repeat(10));
        }
        s + "]><svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><text>&a8;</text></svg>"
    };
    let deep = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>{}{}</svg>",
        "<g>".repeat(70),
        "</g>".repeat(70)
    );
    let missing = r#"<svg xmlns="http://www.w3.org/2000/svg" width="150" height="50"><text x="5" y="30" font-family="NoSuchFont123">Hello</text></svg>"#;
    let huge = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"><rect width="100000" height="100000" fill="blue"/></svg>"#;
    // 一张 1×1 红色 PNG。
    let data = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="20" height="20" href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"/></svg>"#;
    let anim = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="20" height="20"><animate attributeName="x" from="0" to="50" dur="1s"/></rect></svg>"#;
    [
        ("diagram.svg", diagram),
        ("script.svg", script),
        ("entity.svg", entity),
        ("laughs.svg", &laughs),
        ("deep.svg", &deep),
        ("missing-font.svg", missing),
        ("huge.svg", huge),
        ("data-image.svg", data),
        ("anim.svg", anim),
    ]
    .into_iter()
    .map(|(name, text)| (name.into(), text.as_bytes().to_vec()))
    .collect()
}
