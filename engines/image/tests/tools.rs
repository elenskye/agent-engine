//! 工具包：清单过 engine-core 的自检，每份清单的例子都跑一遍。
//! 例子里的文件在 `samples/out/`，测试先把生成样本写进去。

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::LocalHost;

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        engine_image::samples::write_all(std::path::Path::new("samples/out")).unwrap();
    });
}

#[test]
fn manifest_passes_the_self_check_and_every_example_runs() {
    samples();
    let toolkit = engine_image::tools::toolkit();
    let names: Vec<&str> = toolkit.manifest().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["image_info", "image_prep", "image_crop", "image_render_svg"]
    );
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    toolkit.check_examples(&host.ctx(&cancel)).unwrap();
}
