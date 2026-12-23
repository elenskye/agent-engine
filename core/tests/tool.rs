use engine_core::{
    overrides::{Overrides, apply, to_anthropic, to_openai},
    tool::{SpecError, ToolSpec, check_all},
};
use serde_json::json;

fn specs() -> Vec<ToolSpec> {
    [
        include_str!("../examples/demo/tools/demo_echo.json"),
        include_str!("../examples/demo/tools/demo_read.json"),
        include_str!("../examples/demo/tools/demo_meter.json"),
        include_str!("../examples/demo/tools/demo_find.json"),
    ]
    .into_iter()
    .map(|source| serde_json::from_str(source).unwrap())
    .collect()
}

#[test]
fn checks_demo_and_reports_name_and_registration_errors() {
    let specs = specs();
    let names = ["demo_echo", "demo_read", "demo_meter", "demo_find"];
    check_all(&specs, &names).unwrap();
    assert_eq!(
        check_all(&specs, &names[..3]),
        Err(SpecError::MissingImplementation("demo_find".into()))
    );
    assert_eq!(
        check_all(&specs[..3], &names),
        Err(SpecError::MissingSpec("demo_find".into()))
    );
    assert_eq!(
        check_all(&specs[..1], &["demo_echo", "demo_echo"]),
        Err(SpecError::DuplicateImplementation("demo_echo".into()))
    );
    assert_eq!(
        check_all(&[specs[0].clone(), specs[0].clone()], &names[..1]),
        Err(SpecError::DuplicateName("demo_echo".into()))
    );

    let mut spec = specs[0].clone();
    for name in [
        "echo",
        "Demo_echo",
        "demo__echo",
        "demo_echo_",
        &format!("demo_{}", "x".repeat(60)),
    ] {
        spec.name = name.into();
        assert_eq!(
            check_all(std::slice::from_ref(&spec), &[name]),
            Err(SpecError::InvalidName(name.into()))
        );
    }
}

#[test]
fn rejects_bad_defaults_unsupported_schema_and_reserved_errors() {
    let specs = specs();
    let mut meter = specs[2].clone();
    meter.params["properties"]["units"]["default"] = json!(1001);
    let failure = check_all(std::slice::from_ref(&meter), &["demo_meter"]).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("params.units.default 超过最大值")
    );

    meter = specs[2].clone();
    meter.result_schema["properties"]["units"]["oneOf"] = json!([]);
    let failure = check_all(&[meter], &["demo_meter"]).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("result_schema.units 不支持关键字 oneOf")
    );

    let mut echo = specs[0].clone();
    echo.params["properties"]["style"]["enum"] = json!(["plain", 1]);
    let failure = check_all(&[echo], &["demo_echo"]).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("params.style.enum 类型应为 string")
    );

    let mut echo = specs[0].clone();
    echo.errors = serde_json::from_value(json!([{
        "kind": "bad_args", "message": "参数有误。", "hint": "请改参数。", "retry": false,
    }]))
    .unwrap();
    let failure = check_all(&[echo], &["demo_echo"]).unwrap_err();
    assert!(failure.to_string().contains("与通用种类冲突"));
}

#[test]
fn revises_names_a_file_param_of_a_tool_that_hands_back_a_file() {
    let read: ToolSpec = specs().remove(1);
    // 不写、写了都读得回来；写了的原样交出去
    assert_eq!(read.revises, None);
    assert!(
        serde_json::to_value(&read)
            .unwrap()
            .get("revises")
            .is_none()
    );

    let mut edit = read.clone();
    assert_eq!(edit.effects.writes, engine_core::tool::Writes::NewBytes);
    edit.revises = Some("file".into());
    check_all(std::slice::from_ref(&edit), &["demo_read"]).unwrap();
    assert_eq!(serde_json::to_value(&edit).unwrap()["revises"], "file");

    // 只看的工具不能写
    let mut looks = read.clone();
    looks.effects.writes = engine_core::tool::Writes::None;
    looks.revises = Some("file".into());
    let failure = check_all(&[looks], &["demo_read"]).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("revises 只给交回新文件的工具写")
    );

    // 指的参数要在、要是 string
    edit.revises = Some("nowhere".into());
    let failure = check_all(&[edit], &["demo_read"]).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("revises 指的参数 nowhere 要是 string")
    );
}

#[test]
fn validates_nested_values_and_preserves_extra_fields() {
    let mut spec = specs().remove(0);
    spec.params = json!({
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "rows": {
                "type": "array", "maxItems": 1,
                "items": {"type": "object", "additionalProperties": true, "properties": {
                    "count": {"type": "integer", "maximum": 9_007_199_254_740_993_u64},
                    "ratio": {"type": "number", "minimum": -0.5, "maximum": 0.5, "default": 0.25},
                    "active": {"type": "boolean", "default": false},
                    "notes": {"type": "null", "default": null}
                }, "required": ["count"]}
            }
        },
        "required": ["rows"],
    });
    let original = json!({"rows":[{"count":2.0,"extra":"保留"}],"extra":{"x":true}});
    let result = spec.prepare_args(&original).unwrap();
    assert_eq!(
        result,
        json!({
            "rows":[{"count":2,"ratio":0.25,"active":false,"notes":null,"extra":"保留"}],
            "extra":{"x":true},
        })
    );
    assert!(original["rows"][0].get("ratio").is_none());
    for invalid in [
        json!(null),
        json!({}),
        json!({"rows":[{}, {}]}),
        json!({"rows":[{}]}),
        json!({"rows":[{"count":3.5}]}),
        json!({"rows":[{"count":null}]}),
        json!({"rows":[{"count":9_007_199_254_740_994_u64}]}),
        json!({"rows":[{"count":1,"ratio":-0.6}]}),
        json!({"rows":[{"count":1,"active":0}]}),
    ] {
        assert!(spec.prepare_args(&invalid).is_err(), "{invalid}");
    }
    assert!(
        spec.prepare_args(&json!({"rows":[{"count":9_007_199_254_740_993_u64}]}))
            .is_ok()
    );
}

#[test]
fn overrides_limits_and_exports_only_effective_tools() {
    let mut specs = specs();
    specs[2].params["properties"]["modes"] = json!({"type":"array","maxItems":4});
    let overrides: Overrides = serde_json::from_value(json!({
        "demo_echo": {"disabled": true},
        "demo_meter": {
            "description": "应用自定义说明",
            "defaults": {"units": 2},
            "limits": {"units": {"minimum": 1,"maximum": 2}, "modes": {"maxItems":2}},
            "confirm": {"kind":"above_usd","usd":0.03}
        }
    }))
    .unwrap();
    let effective = apply(&specs, &overrides).unwrap();
    assert_eq!(
        effective
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["demo_read", "demo_meter", "demo_find"]
    );
    let tool = &effective[1];
    assert_eq!(tool.prepare_args(&json!({})).unwrap()["units"], 2);
    assert_eq!(tool.examples.len(), 1);
    assert_eq!(
        to_anthropic(&effective)[1],
        json!({
            "name":"demo_meter","description":"应用自定义说明","input_schema":tool.params,
        })
    );
    assert_eq!(
        to_openai(&effective)[1],
        json!({
            "type":"function","function":{
                "name":"demo_meter","description":"应用自定义说明","parameters":tool.params,
            },
        })
    );
    for invalid in [
        json!({"missing":{"disabled":true}}),
        json!({"demo_meter":{"limits":{"units":{"maximum":1001}}}}),
        json!({"demo_meter":{"limits":{"units":{"minimum":-1}}}}),
        json!({"demo_meter":{"limits":{"modes":{"maxItems":5}}}}),
        json!({"demo_meter":{"limits":{"units":{"minimum":2}}}}),
        json!({"demo_meter":{"defaults":{"unknown":0}}}),
    ] {
        assert!(apply(&specs, &serde_json::from_value(invalid).unwrap()).is_err());
    }
    assert_eq!(specs[2].params["properties"]["units"]["maximum"], 1000);
}

#[test]
fn find_tools_share_the_query_and_result_shape() {
    let find = specs().remove(3);
    check_all(std::slice::from_ref(&find), &["demo_find"]).unwrap();
    let broken = [
        ("/params/properties/query/type", json!("integer"), "query"),
        ("/params/required", json!(["file"]), "query"),
        ("/params/properties/max_hits/default", json!(10), "max_hits"),
        (
            "/params/properties/context/type",
            json!("number"),
            "context",
        ),
        (
            "/result_schema/properties/total/type",
            json!("number"),
            "total",
        ),
        (
            "/result_schema/required",
            json!(["hits", "total"]),
            "truncated",
        ),
    ];
    for (pointer, value, field) in broken {
        let mut spec = serde_json::to_value(&find).unwrap();
        *spec.pointer_mut(pointer).unwrap() = value;
        let spec: ToolSpec = serde_json::from_value(spec).unwrap();
        let failure = check_all(&[spec], &["demo_find"]).unwrap_err().to_string();
        assert!(
            failure.contains("find 工具") && failure.contains(field),
            "{pointer}: {failure}"
        );
    }
}

#[test]
fn rates_validate_and_survive_manifest_rendering() {
    use engine_core::tool::{Detail, Rate};
    let mut spec = specs().remove(2);
    assert!(serde_json::to_value(&spec).unwrap().get("rates").is_none());
    let rate = Rate {
        service: "other".into(),
        unit: "request".into(),
        usd_per_unit: 0.125,
    };
    spec.rates.push(rate.clone());
    check_all(&[spec.clone()], &["demo_meter"]).unwrap();
    for detail in [Detail::Brief, Detail::Full] {
        let encoded = serde_json::to_value(spec.render(detail)).unwrap();
        assert_eq!(encoded["rates"][0]["service"], "other");
    }
    let changed = apply(
        &[spec.clone()],
        &serde_json::from_value(json!({"demo_meter":{"description":"新说明"}})).unwrap(),
    )
    .unwrap();
    assert_eq!(changed[0].rates, spec.rates);

    assert!(
        serde_json::from_value::<Rate>(json!({
            "service": "other", "unit": "request", "usd_per_unit": 0.1, "extra": true
        }))
        .is_err()
    );
    let mut free = specs().remove(0);
    free.rates = vec![rate.clone()];
    assert!(check_all(&[free], &["demo_echo"]).is_err());

    for rates in [
        vec![rate.clone(), rate.clone()],
        vec![Rate {
            service: "demo".into(),
            unit: "项".into(),
            ..rate.clone()
        }],
        vec![Rate {
            service: " ".into(),
            ..rate.clone()
        }],
        vec![Rate {
            unit: "".into(),
            ..rate.clone()
        }],
        vec![Rate {
            usd_per_unit: -0.1,
            ..rate.clone()
        }],
        vec![Rate {
            usd_per_unit: f64::INFINITY,
            ..rate
        }],
    ] {
        spec.rates = rates;
        assert!(
            check_all(&[spec.clone()], &["demo_meter"]).is_err(),
            "{:?}",
            spec.rates
        );
    }
}

#[test]
fn summary_is_optional_and_renders_as_one_line() {
    use engine_core::tool::{Detail, MAX_SUMMARY, estimate, index};
    let mut specs = specs();
    assert!(
        serde_json::to_value(&specs[0])
            .unwrap()
            .get("summary")
            .is_none()
    );
    let title = specs[1].title.clone();
    specs[0].summary = Some("回显文字".into());
    for detail in [Detail::Brief, Detail::Full] {
        assert_eq!(specs[0].render(detail).summary, specs[0].summary);
    }
    assert_eq!(
        index([&specs[1], &specs[0]]),
        format!("demo_read：{title}\ndemo_echo：回显文字")
    );
    assert_eq!(index([]), "");
    assert_eq!(estimate(""), 0);
    assert_eq!(estimate("abc中文d"), 4);
    assert_eq!(estimate("abc"), 1);
    assert_eq!(estimate("😀"), 1);
    for summary in [
        "".into(),
        " ".into(),
        "甲\n乙".into(),
        "甲\r乙".into(),
        "字".repeat(MAX_SUMMARY + 1),
    ] {
        specs[0].summary = Some(summary);
        assert!(
            check_all(&specs[..1], &["demo_echo"])
                .unwrap_err()
                .to_string()
                .contains("summary")
        );
    }
    specs[0].summary = Some("字".repeat(MAX_SUMMARY));
    check_all(&specs[..1], &["demo_echo"]).unwrap();
}

#[test]
fn model_exports_slim_brief_and_already_rendered_full_schema() {
    use engine_core::{
        overrides::slim_params,
        tool::{Detail, definition_estimate, estimate},
    };
    let mut spec = specs().remove(0);
    spec.params["properties"]["extra"] = json!({"type":"string", "default":""});
    spec.params["properties"]["n"] = json!({"type":"integer","maximum":16384,"default":3});
    spec.details = Some("长说明".into());
    let original = spec.clone();
    for detail in [Detail::Brief, Detail::Full] {
        let rendered = spec.render(detail);
        assert_eq!(rendered.params["properties"]["extra"]["default"], "");
        let mut expected = rendered.clone();
        slim_params(&mut expected.params);
        let openai = to_openai(std::slice::from_ref(&rendered));
        let anthropic = to_anthropic(std::slice::from_ref(&rendered));
        assert_eq!(openai[0]["function"]["parameters"], expected.params);
        assert_eq!(anthropic[0]["input_schema"], expected.params);
        assert_eq!(openai[0]["function"]["description"], rendered.description);
        assert_eq!(anthropic[0]["description"], rendered.description);
        assert!(
            expected.params["properties"]["extra"]
                .get("default")
                .is_none()
        );
        assert_eq!(
            definition_estimate(&expected),
            estimate(&openai[0]["function"].to_string())
        );
    }
    assert_eq!(spec, original);
}

#[test]
fn model_exports_hide_host_only_parameters() {
    use engine_core::tool::Detail;
    let mut spec = specs().remove(0);
    spec.params["properties"]["payload"] =
        json!({"type":"string","host_only":true,"default":"abc"});
    spec.params["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("payload"));
    check_all(&[spec.clone()], &["demo_echo"]).unwrap();
    assert_eq!(
        spec.prepare_args(&json!({"text":"x","payload":"host"}))
            .unwrap()["payload"],
        "host"
    );
    assert!(
        spec.prepare_args(&json!({"text":"x","payload":42}))
            .is_err()
    );
    for exported in [
        spec.render(Detail::Brief).params,
        spec.render(Detail::Full).params,
        to_openai(&[spec.clone()])[0]["function"]["parameters"].clone(),
        to_anthropic(&[spec.clone()])[0]["input_schema"].clone(),
    ] {
        assert!(exported["properties"].get("payload").is_none());
        assert_eq!(exported["required"], json!(["text"]));
    }
}

#[test]
fn file_args_finds_every_declared_file_in_order() {
    let mut spec: ToolSpec = serde_json::from_value(json!({
        "name": "demo_files", "title": "t", "description": "d",
        "params": {"type": "object", "properties": {
            "file": {"type": "string"},
            "sources": {"type": "array", "items": {"type": "string"}},
            "ops": {"type": "array", "items": {"type": "object", "properties": {"path": {"type": "string"}}}},
            "doc": {"type": "object", "additionalProperties": true}
        }},
        "result": "r", "result_schema": {"type": "object"}, "errors": [],
        "cost": {"kind": "free"}, "confirm": {"kind": "never"},
        "effects": {"network": false, "writes": "none"},
        "files": ["file", "sources[]", "ops[].path", "doc.**.src"],
        "examples": [{"args": {"file": "a", "sources": ["b"], "ops": [{"path": "c"}], "doc": {"src": "d"}}, "expect": {"contains": "x"}}]
    }))
    .unwrap();
    let check = |spec: &ToolSpec| check_all(std::slice::from_ref(spec), &["demo_files"]);
    check(&spec).unwrap();

    let mut args = json!({
        "doc": {"src": "g", "blocks": [{"src": "h", "rows": [[{"src": "i"}]]}, {"text": "src"}]},
        "ops": [{"path": "d"}, {"action": "delete"}, {"path": 3}, {"path": " "}],
        "sources": ["b", "c"], "file": "a"
    });
    let found: Vec<_> = spec
        .file_args(&mut args)
        .into_iter()
        .map(|(path, value)| {
            let old = value.as_str().unwrap().to_owned();
            *value = json!(format!("/{old}"));
            (path.to_owned(), old)
        })
        .collect();
    let want = [
        ("file", "a"),
        ("sources[]", "b"),
        ("sources[]", "c"),
        ("ops[].path", "d"),
        ("doc.**.src", "i"),
        ("doc.**.src", "h"),
        ("doc.**.src", "g"),
    ];
    assert_eq!(found, want.map(|(p, v)| (p.to_owned(), v.to_owned())));
    assert_eq!(args["doc"]["blocks"][0]["rows"][0][0]["src"], "/i");
    assert_eq!(args["ops"][3]["path"], " ");
    // 还没校验过的参数：形状不对的跳过，不出错
    assert!(
        spec.file_args(&mut json!({"file": ["a"], "sources": "b", "ops": {}}))
            .is_empty()
    );
    assert!(spec.file_args(&mut json!(null)).is_empty());

    let examples = std::mem::take(&mut spec.examples[0].args);
    assert!(
        check(&spec)
            .unwrap_err()
            .to_string()
            .contains("没有示例用到")
    );
    spec.examples[0].args = examples;

    for (files, why) in [
        (vec!["sources[]"], "file 是文件"),
        (vec!["file", "file"], "重复"),
        (vec!["file", "sources"], "指不到"),
        (vec!["file", "ops[].src"], "指不到"),
        (vec!["file", "ops[.path"], "写法不对"),
        (vec!["file", "doc.**"], "写法不对"),
        (vec!["file", "nowhere.**.src"], "指不到"),
    ] {
        spec.files = files.into_iter().map(str::to_owned).collect();
        let error = check(&spec).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
}
