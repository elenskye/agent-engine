use engine_ppt::{
    Document, Open,
    model::{Fill, Kind, Rgb},
};
use serde_json::Value;

fn rgb(actual: Rgb, expected: &Value, tolerance: u8, label: &str) {
    let expected: Rgb = expected.as_str().unwrap().parse().unwrap();
    assert!(
        actual
            .0
            .iter()
            .zip(expected.0)
            .all(|(a, b)| a.abs_diff(b) <= tolerance),
        "{label}: {actual} != {expected}"
    );
}
#[test]
fn eval_powerpoint() {
    let deck = Document::open(&include_bytes!("fixtures/eval.pptx")[..], &Open::default()).unwrap();
    let expected: Vec<Value> = serde_json::from_str(include_str!("fixtures/eval.json")).unwrap();
    assert_eq!(deck.deck().pages.len(), expected.len());
    for (page, case) in deck.deck().pages.iter().zip(&expected) {
        let label = case["case"].as_str().unwrap();
        if label.starts_with("color") {
            let Fill::Solid(color) = &page.elements[0].fill.as_ref().unwrap().value else {
                panic!("{label}")
            };
            // 灰度是近似公式，其余每通道至多差 1。
            rgb(
                color.rgb,
                &case["rgb"],
                if label == "color gray" { 8 } else { 1 },
                label,
            );
        } else if label.starts_with("group") {
            let e = page
                .walk()
                .find(|e| e.name == case["name"].as_str().unwrap())
                .unwrap();
            let f = e.frame.as_ref().unwrap().value;
            for (a, b) in [f.x, f.y, f.width, f.height]
                .into_iter()
                .zip(case["box_pt"].as_array().unwrap())
            {
                assert!(
                    (a as f64 / 12700.0 - b.as_f64().unwrap()).abs() <= 0.01,
                    "{label}: {a} != {b}"
                );
            }
            assert_eq!(
                f.rotation as f64 / 60000.0,
                case["rot"].as_f64().unwrap(),
                "{label}"
            );
        } else {
            let Kind::Table(table) = &page.elements[0].kind else {
                panic!("{label}")
            };
            for (cell, expected) in table
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .zip(case["cells"].as_array().unwrap())
            {
                let props = &cell.text.paras[0].spans[0].props;
                assert_eq!(
                    props.size.value as f64 / 100.0,
                    expected["size_pt"].as_f64().unwrap(),
                    "{label}"
                );
                assert_eq!(
                    props.latin.value.name,
                    expected["font"].as_str().unwrap(),
                    "{label}"
                );
                assert_eq!(
                    props.bold.value,
                    expected["bold"].as_bool().unwrap(),
                    "{label}"
                );
                assert_eq!(
                    props.italic.value,
                    expected["italic"].as_bool().unwrap(),
                    "{label}"
                );
                rgb(
                    props.color.value.as_ref().unwrap().rgb,
                    &expected["rgb"],
                    1,
                    label,
                );
            }
        }
    }
}
