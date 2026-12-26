#![cfg(all(target_os = "macos", feature = "samples", feature = "fake"))]

use std::{collections::BTreeMap, io::Write, sync::Arc};

use engine_core::{call::NamedTempFile, command::run_kit};
use engine_pdf::{
    Cancel, Document, ImageFormat,
    mathpix::{FakeTransport, Method, Options},
    samples::Sample,
    tools::{
        self, Approve, AttachmentContent, Ctx, Files, Keys, Override, Overrides, Prices, Quote,
        ToolError, ToolSpec,
    },
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

struct Host {
    files: BTreeMap<String, Vec<u8>>,
    secrets: BTreeMap<String, String>,
    yes: bool,
}

impl Files for Host {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| ToolError::of("file"))
    }
}

impl Keys for Host {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        self.secrets.get(name).cloned().map(Zeroizing::new)
    }
}

impl Approve for Host {
    fn ask(&self, _: &ToolSpec, _: Option<&Quote>) -> bool {
        self.yes
    }
}

impl Host {
    fn ctx<'a>(&'a self, cancel: &'a Cancel, prices: &'a Prices) -> Ctx<'a> {
        Ctx {
            files: self,
            keys: self,
            approve: self,
            cancel,
            prices,
            progress: &|_| {},
        }
    }
}

#[test]
fn runs_every_manifest_example_with_generated_files_and_mock_mathpix() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let mut host = Host {
        files: [
            ("mixed.pdf", Sample::Mixed),
            ("locked.pdf", Sample::Locked),
            ("not_pdf.txt", Sample::NotPdf),
            ("outline.pdf", Sample::Outline),
            ("form.pdf", Sample::Form),
            ("annotated.pdf", Sample::Annotated),
            ("text_en.pdf", Sample::TextEn),
            ("text_zh.pdf", Sample::TextZh),
        ]
        .into_iter()
        .map(|(path, sample)| (format!("samples/out/{path}"), sample.generate().unwrap()))
        .collect(),
        secrets: [
            ("mathpix_app_id".into(), "fixture-app".into()),
            ("mathpix_app_key".into(), "fixture-key".into()),
        ]
        .into(),
        yes: true,
    };
    let doc = Document::from_bytes(&host.files["samples/out/mixed.pdf"]).unwrap();
    let jpeg = doc.render(1, ImageFormat::Jpeg, 256).unwrap();
    host.files
        .insert("samples/out/read-page.jpg".into(), jpeg.bytes);
    let fake = Arc::new(FakeTransport::echo());
    let kit = tools::toolkit_with_mathpix(Options {
        transport: fake.clone(),
        ..quiet()
    });
    let ctx = host.ctx(&cancel, &prices);
    assert_eq!(tools::manifest().len(), 17);
    assert_eq!(
        kit.manifest()
            .iter()
            .map(|spec| spec.examples.len())
            .sum::<usize>(),
        35
    );
    let kit = if cfg!(feature = "pdfium") {
        kit
    } else {
        let unavailable = ["pdf_objects", "pdf_redact"];
        for name in unavailable {
            let spec = kit
                .manifest()
                .iter()
                .find(|spec| spec.name == name)
                .unwrap();
            let err = kit.call(name, &spec.examples[0].args, &ctx).unwrap_err();
            assert_eq!(err.kind, "pdfium_unavailable");
        }
        let overrides = unavailable
            .into_iter()
            .map(|name| {
                (
                    name.to_owned(),
                    Override {
                        disabled: true,
                        ..Override::default()
                    },
                )
            })
            .collect::<Overrides>();
        kit.with_overrides(&overrides).unwrap()
    };
    kit.check_examples(&ctx).unwrap();
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|request| request.method == Method::Post)
            .count(),
        1
    );
}

#[test]
fn mathpix_preparation_cannot_upload_and_zero_price_is_rejected() {
    let bytes = Sample::Mixed.generate().unwrap();
    let fake = Arc::new(FakeTransport::echo());
    let mut pdf = NamedTempFile::new().unwrap();
    pdf.write_all(&bytes).unwrap();
    let args = json!({"file":pdf.path(),"pages":[4,1,4]});
    let terminal = |kit: &tools::Toolkit<Options>| {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_kit(
            kit,
            &["call", "pdf_mathpix", &args.to_string(), "--json"],
            &mut stdout,
            &mut stderr,
        );
        (code, serde_json::from_slice::<Value>(&stdout).unwrap())
    };
    // the terminal follows the spend rule: $0.01 runs without --yes (no keys here, so it stops at auth, nothing sent)
    let kit = tools::toolkit_with_mathpix(Options {
        transport: fake.clone(),
        ..quiet()
    });
    let (code, reply) = terminal(&kit);
    assert_eq!((code, &reply["error"]["kind"]), (1, &json!("auth")));
    assert!(fake.requests().is_empty());
    // the last day near $20 (every app): only the quote and why, exit 3
    let dir = std::env::temp_dir().join(format!("engine-pdf-cli-spend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ledger = engine_pdf::mathpix::spend::Ledger::At(dir.clone());
    let near = Options {
        transport: fake.clone(),
        ledger,
        ..quiet()
    };
    near.book()
        .record(&engine_pdf::mathpix::spend::Entry {
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            app: "Peck".into(),
            service: "Mathpix".into(),
            unit: "page".into(),
            units: 999.0,
            usd: 19.995,
            estimated: false,
        })
        .unwrap();
    let (code, reply) = terminal(&tools::toolkit_with_mathpix(near));
    assert_eq!(code, 3);
    assert_eq!(reply["tool"], "pdf_mathpix");
    assert_eq!(reply["quote"]["units"].as_f64(), Some(2.0));
    assert_eq!(reply["quote"]["usd"], 0.01);
    assert!(
        reply["why"].as_str().unwrap().contains("最近 24 小时已花"),
        "{reply}"
    );
    assert!(fake.requests().is_empty());

    // an App that asks every time (overrides can only make it stricter): no means not a single request
    let always = tools::Override {
        confirm: Some(tools::Confirm::Always),
        ..tools::Override::default()
    };
    let kit = tools::toolkit_with_mathpix(Options {
        transport: fake.clone(),
        ..quiet()
    })
    .with_overrides(&[("pdf_mathpix".to_string(), always)].into())
    .unwrap();
    let mut host = Host {
        files: [(pdf.path().to_str().unwrap().to_owned(), bytes)].into(),
        secrets: [
            ("mathpix_app_id".into(), "fixture-app".into()),
            ("mathpix_app_key".into(), "fixture-key".into()),
        ]
        .into(),
        yes: false,
    };
    let cancel = Cancel::new();
    let mut prices = Prices::default();
    prices.set("Mathpix", "page", 0.0);
    let ctx = host.ctx(&cancel, &prices);
    for name in ["pdf_mathpix_quote", "pdf_mathpix"] {
        assert_eq!(kit.call(name, &args, &ctx).unwrap_err().kind, "bad_args");
    }
    prices.set("Mathpix", "page", 0.0125);
    let ctx = host.ctx(&cancel, &prices);
    let quote = kit.call("pdf_mathpix_quote", &args, &ctx).unwrap();
    assert_eq!(quote.data["pages"], json!([1, 4]));
    assert_eq!(quote.data["usd"], 0.025);
    assert_eq!(
        kit.call("pdf_mathpix", &args, &ctx).unwrap_err().kind,
        "denied"
    );
    assert!(fake.requests().is_empty());

    host.yes = true;
    // 准备以后单价变了：不照新价发请求，要重新报价
    let prepared = kit
        .prepare("pdf_mathpix", &args, &host.ctx(&cancel, &prices))
        .unwrap()
        .approve();
    let mut raised = Prices::default();
    raised.set("Mathpix", "page", 4.0);
    let error = kit.run(prepared, &host.ctx(&cancel, &raised)).unwrap_err();
    assert_eq!(error.kind, "denied");
    assert!(error.message.contains("单价"), "{}", error.message);
    assert!(fake.requests().is_empty());

    let ctx = host.ctx(&cancel, &prices);
    let mut args = args;
    args["lines"] = true.into();
    args["mmd_zip"] = true.into();
    let output = kit.call("pdf_mathpix", &args, &ctx).unwrap();
    assert_eq!(output.data["remote_deleted"], true);
    assert_eq!(output.usage.unwrap().usd, 0.0);
    let lines = output
        .attachments
        .iter()
        .find(|item| item.filename == "mathpix-lines.json")
        .unwrap();
    let AttachmentContent::Bytes(bytes) = &lines.content else {
        panic!("期望行数据字节")
    };
    let lines: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(lines["pages"][1]["page"], 4);
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|request| request.method == Method::Post)
            .count(),
        1
    );
}

#[test]
fn app_overrides_affect_manifest_and_execution() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("allowed".into(), Sample::Mixed.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: false,
    };
    let overrides: Overrides = serde_json::from_value(json!({
        "pdf_render": {
            "description":"应用的页图说明。",
            "defaults":{"format":"png","max_side":128},
            "limits":{"max_side":{"maximum":256}},
            "confirm":{"kind":"always"}
        },
        "pdf_info": {"disabled":true}
    }))
    .unwrap();
    let kit = tools::toolkit_with_mathpix(quiet())
        .with_overrides(&overrides)
        .unwrap();
    let ctx = host.ctx(&cancel, &prices);
    let args = json!({"file":"allowed","page":1});
    let spec = kit
        .manifest()
        .iter()
        .find(|spec| spec.name == "pdf_render")
        .unwrap();
    assert_eq!(spec.description, "应用的页图说明。");
    assert!(!kit.manifest().iter().any(|spec| spec.name == "pdf_info"));
    assert_eq!(
        kit.call("pdf_info", &args, &ctx).unwrap_err().kind,
        "bad_args"
    );
    assert_eq!(
        kit.call("pdf_render", &args, &ctx).unwrap_err().kind,
        "denied"
    );
    assert_eq!(
        kit.call(
            "pdf_render",
            &json!({"file":"allowed","page":1,"max_side":257}),
            &ctx
        )
        .unwrap_err()
        .kind,
        "bad_args"
    );
    let mut host = host;
    host.yes = true;
    let output = kit
        .call("pdf_render", &args, &host.ctx(&cancel, &prices))
        .unwrap();
    assert_eq!(output.data["format"], "png");
    assert_eq!(output.data["height"], 128);
    assert_eq!(output.attachments[0].mime_type, "image/png");
}

#[test]
fn host_passwords_and_read_continuation_are_scoped_to_the_call() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [
            ("sealed".into(), Sample::Locked.generate().unwrap()),
            ("multi".into(), Sample::Mixed.generate().unwrap()),
        ]
        .into(),
        secrets: [(
            "pdf_password:sealed".into(),
            engine_pdf::samples::LOCKED_PASSWORD.into(),
        )]
        .into(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let info = tools::call("pdf_info", &json!({"file":"sealed"}), &ctx).unwrap();
    assert_eq!(info.data["info"]["encrypted"], true);
    let error = tools::call(
        "pdf_read",
        &json!({"file":"multi","images":false,"password":"never reflect"}),
        &ctx,
    )
    .unwrap_err();
    assert_eq!(error.kind, "bad_args");
    assert!(error.hint.contains("不认识的参数：password"));
    assert!(!error.hint.contains("never reflect"));
    let first = tools::call("pdf_read", &json!({"file":"multi","images":false}), &ctx).unwrap();
    let next = first.next.unwrap();
    assert_eq!(next["start_page"], 6);
    assert!(next.get("password").is_none());
    let mut changed = next.clone();
    changed["file"] = json!("sealed");
    assert_eq!(
        tools::call("pdf_read", &changed, &ctx).unwrap_err().kind,
        "stale_cursor"
    );
    let last = tools::call("pdf_read", &next, &ctx).unwrap();
    let pages = last.data["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 5);
    assert_eq!(pages[0]["index"], 6);
    assert_eq!(pages[4]["index"], 10);
    assert!(last.next.is_none());
}

/// 仿 JSTOR：第 1 页是一张满是「字」的图（一行行 3×5 的黑块）上盖一行声明，第 2 页只有这行声明。
fn stamped_scan() -> Vec<u8> {
    let (width, height) = (300, 400);
    let mut bits = vec![0xffu8; width / 8 * height + height]; // 1 位灰度，每行补齐到整字节
    let stride = width.div_ceil(8);
    for line in (20..380).step_by(10) {
        for glyph in (20..280).step_by(5) {
            for y in line..line + 5 {
                for x in glyph..glyph + 3 {
                    bits[y * stride + x / 8] &= !(0x80 >> (x % 8));
                }
            }
        }
    }
    let hex = bits[..stride * height]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let stamp = "BT /F1 7 Tf 150 20 Td (This content downloaded from 128.111.121.42 on Thu, 17 Mar 2016) Tj ET";
    let scan = format!(
        "q 612 0 0 792 0 0 cm BI /W {width} /H {height} /CS /G /BPC 1 /F /AHx ID {hex}> EI Q {stamp}"
    );
    engine_pdf::samples::raw_pdf(
        "",
        &[
            ("/MediaBox [0 0 612 792]", &scan),
            ("/MediaBox [0 0 612 792]", stamp),
        ],
    )
}

#[test]
fn results_say_when_the_text_layer_is_only_a_stamp_on_a_scan() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [
            ("stamped".into(), stamped_scan()),
            ("text".into(), Sample::TextEn.generate().unwrap()),
        ]
        .into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let read = tools::call(
        "pdf_read",
        &json!({"file":"stamped","pages":[1,2],"images":false}),
        &ctx,
    )
    .unwrap();
    let pages = read.data["pages"].as_array().unwrap();
    assert_eq!(pages[0]["source"], "text");
    assert_eq!(pages[0]["note"], "hidden_text");
    assert!(pages[1].get("note").is_none(), "只有那行声明的页不提示");
    assert_eq!(read.text.matches("用 pdf_ocr 识别这一页").count(), 1);

    let found = tools::call(
        "pdf_find",
        &json!({"file":"stamped","query":"content downloaded"}),
        &ctx,
    )
    .unwrap();
    assert_eq!(found.data["total"], 2);
    assert_eq!(found.data["notes"], json!({"hidden_text": [1]}));
    assert!(found.text.contains("第 1 页的文字层只有几行"));

    let plain = tools::call("pdf_read", &json!({"file":"text","images":false}), &ctx).unwrap();
    assert!(
        plain.data["pages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|page| page.get("note").is_none())
    );
    assert!(!plain.text.contains("提示"));
    let found = tools::call("pdf_find", &json!({"file":"text","query":"harbor"}), &ctx).unwrap();
    assert!(found.data.get("notes").is_none());
}

/// 不开 PDFium 时碎行的页：交回原样的碎行，提示用 pdf_ocr；带 ocr 就识别出整句。
#[cfg(not(feature = "pdfium"))]
#[test]
fn read_says_when_the_text_layer_is_fragmented() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("notion".into(), engine_pdf::samples::fragmented())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let read = tools::call("pdf_read", &json!({"file":"notion","images":false}), &ctx).unwrap();
    let page = &read.data["pages"][0];
    assert_eq!(page["source"], "no_text");
    assert_eq!(page["note"], "fragmented");
    assert!(read.text.contains("用 pdf_ocr 识别这一页"));

    let read = tools::call(
        "pdf_read",
        &json!({"file":"notion","images":false,"ocr":true}),
        &ctx,
    )
    .unwrap();
    let page = &read.data["pages"][0];
    assert_eq!(page["source"], "ocr");
    // 不钉某一行：macOS 每次编译 Vision 模型（按程序名缓存）结果不全一样，个别版本会漏几行。
    // 认出的整句过半，就说明走的是识别而不是碎行。
    let text = page["text"].as_str().unwrap();
    let whole = engine_pdf::samples::FRAGMENTED_TEXT
        .iter()
        .filter(|line| text.contains(*line))
        .count();
    assert!(
        whole * 2 >= engine_pdf::samples::FRAGMENTED_TEXT.len(),
        "{whole} 句"
    );
}

/// 没编进表格识别时，要了表格也照旧交回字，并且说明。
#[test]
fn ocr_says_when_tables_cannot_be_read() {
    if engine_image::vision::tables::available() {
        return;
    }
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("mixed".into(), Sample::Mixed.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let call = |args| tools::call("pdf_ocr", &args, &ctx).unwrap();
    let plain = call(json!({"file":"mixed","pages":[2]}));
    let asked = call(json!({"file":"mixed","pages":[2],"tables":true}));
    assert!(plain.data.get("tables_unavailable").is_none());
    assert_eq!(asked.data["tables_unavailable"], true);
    assert_eq!(asked.data["pages"], plain.data["pages"]);
    assert_eq!(
        asked.text,
        format!(
            "认表格的行列要 macOS 26，这里只有识别出的文字。\n\n{}",
            plain.text
        )
    );
}

/// 测试不碰所有 App 共用的账本。
fn quiet() -> Options {
    Options {
        ledger: engine_pdf::mathpix::spend::Ledger::Off,
        ..Options::default()
    }
}

#[test]
fn the_spend_rule_asks_above_half_a_dollar_or_past_five_a_day() {
    use engine_pdf::mathpix::spend::{Entry, Ledger};
    let dir = std::env::temp_dir().join(format!("engine-pdf-tools-spend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ledger = Ledger::At(dir.clone());
    let bytes = Sample::Mixed.generate().unwrap();
    let fake = Arc::new(FakeTransport::echo());
    let kit = tools::toolkit_with_mathpix(Options {
        transport: fake.clone(),
        ledger: ledger.clone(),
        ..quiet()
    });
    let mut host = Host {
        files: [("mixed".to_owned(), bytes)].into(),
        secrets: [
            ("mathpix_app_id".into(), "fixture-app".into()),
            ("mathpix_app_key".into(), "fixture-key".into()),
        ]
        .into(),
        yes: false,
    };
    let cancel = Cancel::new();
    let prices = Prices::default();
    let posts = || {
        fake.requests()
            .iter()
            .filter(|r| r.method == Method::Post)
            .count()
    };
    let args = json!({"file":"mixed","pages":[2]});
    // $0.005: no one asked, it runs (simulated: nothing goes in the ledger)
    let quote = kit
        .call("pdf_mathpix_quote", &args, &host.ctx(&cancel, &prices))
        .unwrap();
    assert_eq!(
        (quote.data["ask"].clone(), quote.data["why"].clone()),
        (json!(false), json!(""))
    );
    assert!(quote.text.contains("不用先问用户"), "{}", quote.text);
    kit.call("pdf_mathpix", &args, &host.ctx(&cancel, &prices))
        .unwrap();
    assert_eq!(posts(), 1);
    let book = ledger.book("pdf", "Mathpix");
    assert!(book.entries(std::time::UNIX_EPOCH).is_empty());
    // over $3 at once: asked; no means not a single request
    let mut dear = Prices::default();
    dear.set("Mathpix", "page", 2.0);
    let two = json!({"file":"mixed","pages":[1,2]});
    let quote = kit
        .call("pdf_mathpix_quote", &two, &host.ctx(&cancel, &dear))
        .unwrap();
    assert_eq!(quote.data["ask"], true);
    assert_eq!(
        kit.call("pdf_mathpix", &two, &host.ctx(&cancel, &dear))
            .unwrap_err()
            .kind,
        "denied"
    );
    assert_eq!(posts(), 1);
    // every app's last day near $20: a small one is asked too
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    book.record(&Entry {
        at: now - 60,
        app: "Peck".into(),
        service: "Mathpix".into(),
        unit: "page".into(),
        units: 999.0,
        usd: 19.998,
        estimated: false,
    })
    .unwrap();
    let quote = kit
        .call("pdf_mathpix_quote", &args, &host.ctx(&cancel, &prices))
        .unwrap();
    assert!(
        quote.data["why"]
            .as_str()
            .unwrap()
            .contains("最近 24 小时已花"),
        "{}",
        quote.data
    );
    assert_eq!(
        kit.call("pdf_mathpix", &args, &host.ctx(&cancel, &prices))
            .unwrap_err()
            .kind,
        "denied"
    );
    assert_eq!(posts(), 1);
    host.yes = true;
    kit.call("pdf_mathpix", &args, &host.ctx(&cancel, &prices))
        .unwrap();
    assert_eq!(posts(), 2);
}

#[test]
fn pdf_edit_fills_text_and_checkbox_fields_and_rejects_unknown_fill_keys() {
    use engine_pdf::Document;
    use engine_pdf::edit::FieldValue;

    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("form".into(), Sample::Form.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let out = tools::call(
        "pdf_edit",
        &json!({
            "file": "form",
            "fields": [
                {"name": "name", "text": "张三"},
                {"name": "agree", "checked": true}
            ]
        }),
        &ctx,
    )
    .unwrap();
    let AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!("期望返回 PDF 字节附件");
    };
    let fields = Document::from_bytes(bytes)
        .unwrap()
        .fields(&cancel)
        .unwrap();
    assert_eq!(
        fields.iter().find(|f| f.name == "name").unwrap().value,
        Some(FieldValue::Text("张三".into()))
    );
    assert_eq!(
        fields.iter().find(|f| f.name == "agree").unwrap().value,
        Some(FieldValue::Checked(true))
    );

    let host = Host {
        files: [("form".into(), bytes.clone())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let out = tools::call(
        "pdf_edit",
        &json!({
            "file": "form", "fields": [{"name":"agree", "checked":false}]
        }),
        &ctx,
    )
    .unwrap();
    let AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!("期望返回 PDF 字节附件");
    };
    let fields = Document::from_bytes(bytes)
        .unwrap()
        .fields(&cancel)
        .unwrap();
    assert_eq!(
        fields.iter().find(|f| f.name == "agree").unwrap().value,
        Some(FieldValue::Checked(false))
    );

    let err = tools::call("pdf_edit", &json!({"file":"form","plan":{}}), &ctx).unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.hint.contains("marks") && err.hint.contains("fields"));

    let err = tools::call(
        "pdf_edit",
        &json!({
            "file": "form",
            "fields": [{"name": "agree", "checked": true, "extra": 1}]
        }),
        &ctx,
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
}

/// 空的动作不算改动，和只给 `file` 一样；`outline: []` 是删掉目录，仍算。
#[test]
fn pdf_edit_empty_actions_are_not_changes() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("form".into(), Sample::Form.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let bare = tools::call("pdf_edit", &json!({"file": "没有"}), &ctx).unwrap_err();
    assert_eq!(bare.kind, "bad_args");
    for (key, empty) in [
        ("pages", json!([])),
        ("objects", json!([])),
        ("marks", json!([])),
        ("fields", json!([])),
        ("info", json!({})),
    ] {
        for file in ["没有", "form"] {
            let mut args = json!({"file": file});
            args[key] = empty.clone();
            let err = tools::call("pdf_edit", &args, &ctx).unwrap_err();
            assert_eq!(
                (err.kind, err.message),
                (bare.kind.clone(), bare.message.clone()),
                "{key} {file}"
            );
        }
    }
    let err = tools::call("pdf_edit", &json!({"file": "没有", "outline": []}), &ctx).unwrap_err();
    assert_eq!(err.kind, "file");
    let out = tools::call(
        "pdf_edit",
        &json!({"file": "form", "outline": [], "marks": []}),
        &ctx,
    )
    .unwrap();
    assert_eq!(out.attachments.len(), 1);
}

#[test]
fn pdf_edit_writes_deep_outline_with_more_than_100_grandchildren() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("mixed".into(), Sample::Mixed.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let item =
        |depth| json!({"depth":depth, "title":format!("level {depth}"), "target":{"kind":"none"}});
    let mut items: Vec<_> = (0..=64).map(item).collect();
    items.extend((0..100).map(|_| item(2)));
    items.push(item(0));
    let out = tools::call(
        "pdf_edit",
        &json!({"file":"mixed","outline":items}),
        &host.ctx(&cancel, &prices),
    )
    .unwrap();
    let AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!("期望返回 PDF 字节附件");
    };
    let outline = Document::from_bytes(bytes).unwrap().outline();
    assert_eq!(outline.len(), 2);
    assert_eq!(outline[0].children[0].children.len(), 101);
    let mut node = &outline[0];
    for depth in 1..=64 {
        node = &node.children[0];
        assert_eq!(node.title, format!("level {depth}"));
    }
    assert!(node.children.is_empty());
}

#[test]
fn pdf_find_rects_can_be_used_directly_to_highlight() {
    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("text".into(), engine_pdf::samples::raw_pdf("", &[(
            "/MediaBox [0 0 300 400] /CropBox [10 20 290 380]",
            "BT /F1 14 Tf 30 300 Td (Page one begins at the harbor) Tj 0 -22 Td (before sunrise.) Tj ET",
        )]))].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let found = tools::call(
        "pdf_find",
        &json!({
            "file":"text","query":"Page one begins at the harbor before sunrise.",
            "pages":"1","ocr":false
        }),
        &ctx,
    )
    .unwrap();
    assert_eq!(found.data["total"], 1);
    let location = &found.data["hits"][0]["location"];
    let rects: Vec<engine_pdf::edit::Rect> =
        serde_json::from_value(location["rects"].clone()).unwrap();
    assert_eq!(rects.len(), 2);
    let output = tools::call(
        "pdf_edit",
        &json!({
            "file":"text","marks":[{"source":0,"page":location["page"],"kind":"highlight",
                "rects":location["rects"],"color":"#FFE633"}]
        }),
        &ctx,
    )
    .unwrap();
    let AttachmentContent::Bytes(bytes) = &output.attachments[0].content else {
        panic!("期望返回 PDF 字节附件");
    };
    let document = lopdf::Document::load_mem(bytes).unwrap();
    let annotations = document
        .get_page_annotations(document.get_pages()[&1])
        .unwrap();
    let annotation = annotations
        .iter()
        .find(|a| a.get(b"Subtype").unwrap().as_name().unwrap() == b"Highlight")
        .unwrap();
    let read_numbers = |key: &[u8]| {
        annotation
            .get_deref(key, &document)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|n| f64::from(n.as_float().unwrap()))
            .collect::<Vec<_>>()
    };
    let bounds = read_numbers(b"Rect");
    let quads = read_numbers(b"QuadPoints");
    let expected_bounds = [
        rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min),
        rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
        rects
            .iter()
            .map(|r| r.x + r.width)
            .fold(f64::NEG_INFINITY, f64::max),
        rects
            .iter()
            .map(|r| r.y + r.height)
            .fold(f64::NEG_INFINITY, f64::max),
    ];
    assert_eq!(bounds.len(), 4);
    for (actual, expected) in bounds.iter().zip(expected_bounds) {
        assert!((actual - expected).abs() <= 0.5, "{actual} != {expected}");
    }
    assert_eq!(quads.len(), rects.len() * 8);
    for (quad, rect) in quads.as_chunks::<8>().0.iter().zip(rects) {
        let expected = [
            rect.x,
            rect.y + rect.height,
            rect.x + rect.width,
            rect.y + rect.height,
            rect.x,
            rect.y,
            rect.x + rect.width,
            rect.y,
        ];
        for (actual, expected) in quad.iter().zip(expected) {
            assert!((actual - expected).abs() <= 0.5, "{actual} != {expected}");
        }
    }
}

// 图片标注的 format、bytes 只给调用方：给模型的清单里没有，经工具入口照样收、照样写出。
#[test]
fn host_only_image_fields_still_reach_the_writer() {
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let spec = tools::manifest()
        .iter()
        .find(|spec| spec.name == "pdf_edit")
        .unwrap();
    let shown = spec.render(engine_core::tool::Detail::Full).params;
    let mark = &shown["properties"]["marks"]["items"]["properties"];
    for hidden in ["format", "bytes", "quads"] {
        assert!(mark.get(hidden).is_none(), "{hidden} 不该给模型看");
    }
    assert!(mark.get("rects").is_some());

    let cancel = Cancel::new();
    let prices = Prices::default();
    let host = Host {
        files: [("text".into(), Sample::Mixed.generate().unwrap())].into(),
        secrets: BTreeMap::new(),
        yes: true,
    };
    let ctx = host.ctx(&cancel, &prices);
    let output = tools::call(
        "pdf_edit",
        &json!({"file":"text","marks":[{"source":0,"page":1,"kind":"image",
            "rect":[300,100,120,40],"format":"png","bytes":PNG}]}),
        &ctx,
    )
    .unwrap();
    let AttachmentContent::Bytes(bytes) = &output.attachments[0].content else {
        panic!("期望返回 PDF 字节附件");
    };
    let marked = Document::from_bytes(bytes).unwrap();
    assert!(marked.annotations(1).unwrap().iter().any(|a| matches!(
        &a.mark,
        Some(engine_pdf::edit::MarkKind::Image { bytes, .. }) if bytes.starts_with(b"\x89PNG")
    )));
}
