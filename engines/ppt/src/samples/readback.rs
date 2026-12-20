use std::io::{Cursor, Read, Write};

pub(super) fn variants() -> Vec<(&'static str, Vec<u8>)> {
    let report = super::report();
    let mut out = Vec::new();
    for name in ["resaved.pptx", "edited.pptx", "moved.pptx"] {
        let mut input = zip::ZipArchive::new(Cursor::new(&report)).unwrap();
        let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..input.len() {
            let mut entry = input.by_index(i).unwrap();
            let part = entry.name().unwrap().into_owned();
            if part.starts_with("ppt/slides/slide") && part.ends_with(".xml") {
                let mut xml = String::new();
                entry.read_to_string(&mut xml).unwrap();
                if name == "edited.pptx"
                    && [5, 6, 7, 8, 9, 10]
                        .iter()
                        .any(|i| part == format!("ppt/slides/slide{i}.xml"))
                {
                    xml = xml.replacen(
                        "<a:rPr lang=\"zh-CN\"/>",
                        "<a:rPr lang=\"zh-CN\" sz=\"2600\"/>",
                        1,
                    );
                } else if name == "moved.pptx" && part.ends_with("slide9.xml") {
                    xml = xml.replacen("x=\"952500\"", "x=\"1000000\"", 1);
                } else if name == "resaved.pptx" {
                    xml = xml.replace("<a:pPr lvl=\"0\"/>", "<a:pPr lvl=\"0\"></a:pPr>");
                }
                output
                    .start_file(part, zip::write::SimpleFileOptions::default())
                    .unwrap();
                output.write_all(xml.as_bytes()).unwrap();
            } else {
                output.raw_copy_file(entry).unwrap();
            }
        }
        out.push((name, output.finish().unwrap().into_inner()));
    }
    out
}
