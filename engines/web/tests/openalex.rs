//! OpenAlex 的 Rust 接口、工具、花费和 PDF 附件。
#![cfg(feature = "fake")]

#[path = "support/openalex.rs"]
mod fixtures;

use engine_web::engine_core::{
    Cancel,
    call::{AttachmentContent, Ctx, Keys, LocalHost, Prices, Usage, Zeroizing},
    spend::Ledger,
};
use engine_web::openalex::{Client, Direction, Search, Sort};
use engine_web::tools::{Web, toolkit_with};
use engine_web::transport::{Method, Request, Response, Transport};
use engine_web::{Error, Fake, SeenUrls};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

const DOI: &str = "10.1038/nature14539";
const W: &str = "W2919115771";
const PMID: &str = "26017442";
const KEY: OpenAlexKey = OpenAlexKey(true);

struct OpenAlexKey(bool);

impl Keys for OpenAlexKey {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        (self.0 && name == "openalex").then(|| Zeroizing::new("openalex-test".to_owned()))
    }
}

#[test]
fn rust_client_accepts_doi_prefix_case_openalex_and_pmid_and_restores_abstract() {
    let fake = Fake::new()
        .reply(
            Method::Get,
            "https://openalex.example/works/doi:10.1038/nature14539",
            fixtures::reply(fixtures::WORK, "0"),
        )
        .reply(
            Method::Get,
            "https://openalex.example/works/W2919115771",
            fixtures::reply(fixtures::WORK, "0"),
        )
        .reply(
            Method::Get,
            "https://openalex.example/works/pmid:26017442",
            fixtures::reply(fixtures::WORK, "0"),
        )
        .reply(
            Method::Get,
            "https://openalex.example/works/doi:10.9999/nothing.here",
            Response::with(
                404,
                "application/json",
                include_str!("fixtures/openalex-missing.json"),
            )
            .header("x-ratelimit-cost-usd", "0"),
        );
    let client = Client::new("openalex-test", &fake).with_base("https://openalex.example");
    let cancel = Cancel::new();
    for id in [" HTTPS://DOI.ORG/10.1038/NATURE14539 ", W, "pmid:26017442"] {
        let (work, spent) = client.work(id, &cancel).unwrap();
        let work = work.unwrap();
        assert_eq!(work.id, W);
        assert_eq!(work.doi.as_deref(), Some(DOI));
        assert_eq!(work.pmid.as_deref(), Some(PMID));
        assert_eq!(
            work.abstract_text.as_deref(),
            Some("Learning and more deep learning.")
        );
        assert_eq!(work.venue.as_deref(), Some("Nature"));
        assert_eq!(work.pages.as_deref(), Some("436-444"));
        assert_eq!(
            work.referenced_works,
            ["W1", "W2"],
            "参考文献去掉网址前缀、去重"
        );
        assert!(!work.authors[0].institutions.is_empty());
        assert!(work.has_pdf);
        assert_eq!(spent.usd, 0.0);
        assert!(!spent.estimated);
    }
    assert!(
        client
            .work("10.9999/nothing.here", &cancel)
            .unwrap()
            .0
            .is_none()
    );
    assert!(
        fake.requests()
            .iter()
            .all(|r| r.header("authorization") == Some("Bearer openalex-test"))
    );
}

#[test]
fn mixed_ids_are_grouped_and_only_missing_ids_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new()
        .reply(Method::Get, "https://api.openalex.org/works?filter=doi%3A10.1038%2Fnature14539%7C10.1145%2F3065386&per_page=50",
            fixtures::reply(include_str!("fixtures/openalex-works.json"), "0.0001"))
        .reply(Method::Get, "https://api.openalex.org/works?filter=openalex%3AW2919115771%7CW123&per_page=50",
            fixtures::reply(&json!({"results":[serde_json::from_str::<Value>(fixtures::WORK).unwrap()]}).to_string(), "0.0001"))
        .reply(Method::Get, "https://api.openalex.org/works/pmid:26017442",
            fixtures::reply(fixtures::WORK, "0")));
    let seen = Arc::new(SeenUrls::new());
    let web = Web {
        seen: Some(seen.clone()),
        ledger: Ledger::At(dir.path().into()),
        ..Web::new(fake.clone())
    };
    web.book_for("openalex")
        .record_usage(
            "test",
            &Usage {
                service: "openalex".into(),
                unit: "usd".into(),
                units: 19.9999,
                usd: 19.9999,
                estimated: false,
            },
        )
        .unwrap();
    let kit = toolkit_with(web);
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    let args = json!({"ids": [
        "https://doi.org/10.1038/NATURE14539", W, "W123", "10.1145/3065386", "pmid:26017442",
    ]});
    let prepared = kit.prepare("web_paper", &args, &ctx).unwrap();
    assert!((prepared.quote().unwrap().usd - 0.0002).abs() < 1e-12);
    assert!(prepared.needs_confirm());
    assert_eq!(kit.run(prepared, &ctx).unwrap_err().kind, "denied");
    assert!(fake.requests().is_empty());
    let out = kit
        .run(
            kit.prepare("web_paper", &args, &ctx).unwrap().approve(),
            &ctx,
        )
        .unwrap();
    assert_eq!(out.data["missing"], json!(["W123"]));
    assert_eq!(out.data["works"].as_array().unwrap().len(), 2);
    assert!(out.text.contains("没找到：W123") && out.text.contains("OpenAlex W2919115771"));
    assert_eq!(fake.requests().len(), 3);
    assert!((out.usage.unwrap().usd - 0.0002).abs() < 1e-12);
    let doi = format!("https://doi.org/{DOI}");
    let oa_url = out.data["works"][0]["oa_url"].as_str().unwrap();
    assert!(seen.contains(&doi) && seen.contains(oa_url));
    let local = kit
        .call("web_fetch", &json!({"url": oa_url}), &ctx)
        .unwrap_err();
    assert_eq!(local.kind, "http_status", "已通过出现过的网址检查");
}

#[test]
fn list_quotes_exclude_single_lookups_and_reject_non_dollar_rates() {
    let fake = Arc::new(
        fixtures::examples(Fake::new()).reply(
            Method::Get,
            "https://api.openalex.org/works?filter=openalex%3AW2919115771%7CW123&per_page=50",
            fixtures::reply(
                &json!({"results":[serde_json::from_str::<Value>(fixtures::WORK).unwrap()]})
                    .to_string(),
                "0.0001",
            ),
        ),
    );
    let kit = toolkit_with(Web::new(fake.clone()));
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    for (ids, usd) in [
        (vec![DOI], 0.0),
        (vec![DOI, W], 0.0),
        (vec!["10.1234/a,b", "10.1234/c|d"], 0.0),
        (vec!["10.1234/a,b", W, W], 0.0),
        (vec!["10.1234/a,b", W, "W123"], 0.0001),
    ] {
        let args = json!({"ids": ids});
        assert_eq!(
            kit.prepare("web_paper", &args, &ctx)
                .unwrap()
                .quote()
                .unwrap()
                .usd,
            usd
        );
        let before = fake.requests().len();
        kit.call("web_paper", &args, &ctx).unwrap();
        let requests = fake.requests();
        assert_eq!(
            requests[before..]
                .iter()
                .filter(|r| r.url.contains("?filter="))
                .count(),
            usize::from(usd > 0.0)
        );
    }
    let before = fake.requests().len();
    for override_rate in [0.0, 0.5, 2.0, 1.0] {
        let mut prices = Prices::new();
        prices.set("openalex", "usd", override_rate);
        let ctx = Ctx {
            prices: &prices,
            ..ctx
        };
        let prepared = kit.prepare("web_paper_pdf", &json!({"id": W}), &ctx);
        if override_rate == 1.0 {
            assert_eq!(prepared.unwrap().quote().unwrap().usd, 0.01);
        } else {
            assert_eq!(prepared.err().unwrap().kind, "bad_args");
        }
    }
    assert_eq!(fake.requests().len(), before);
}

#[test]
fn error_classes_and_cancellable_retries_do_not_leak_service_messages() {
    let url = "https://api.openalex.org/works/W2919115771";
    for (status, body, kind, attempts) in [
        (
            429,
            r#"{"reason":"daily_budget","message":"private service text"}"#,
            "quota",
            1,
        ),
        (401, r#"{"message":"private service text"}"#, "auth", 1),
        (403, "private service text", "auth", 1),
        (400, "private service text", "bad_args", 1),
        (429, "private service text", "rate_limited", 4),
        (504, "private service text", "service", 4),
    ] {
        let fake = Arc::new(Fake::new().reply(
            Method::Get,
            url,
            Response::with(status, "application/json", body).header("retry-after", "0"),
        ));
        let kit = toolkit_with(Web::new(fake.clone()));
        let cancel = Cancel::new();
        let host = LocalHost::default();
        let ctx = Ctx {
            keys: &KEY,
            ..host.ctx(&cancel)
        };
        let err = kit
            .call("web_paper", &json!({"ids": [W]}), &ctx)
            .unwrap_err();
        assert_eq!(err.kind, kind);
        assert!(!err.message.contains("private service text"));
        if kind == "quota" {
            assert!(err.message.contains("UTC 零点") && err.message.contains("$1"));
        }
        assert_eq!(fake.requests().len(), attempts);
    }
    let fake = Fake::new();
    let cancel = Cancel::new();
    cancel.cancel();
    let client = Client::new("openalex-test", &fake);
    assert_eq!(client.work(W, &cancel).unwrap_err().error, Error::Cancelled);
    assert!(fake.requests().is_empty());

    let fake = Arc::new(Fake::new());
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &OpenAlexKey(false),
        ..host.ctx(&cancel)
    };
    let err = toolkit_with(Web::new(fake.clone()))
        .call("web_paper", &json!({"ids": [W]}), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "auth");
    assert!(fake.requests().is_empty());
}

#[test]
fn both_citation_directions_and_search_pagination_report_counts_and_request_filters() {
    let fake = fixtures::examples(Fake::new())
        .reply(Method::Get,
            "https://api.openalex.org/works?filter=cites%3AW2919115771&sort=cited_by_count%3Adesc&per_page=3&page=1",
            fixtures::reply(include_str!("fixtures/openalex-cited-by.json"), "0.0001"));
    let cancel = Cancel::new();
    let client = Client::new("openalex-test", &fake);
    let (page, spent) = client
        .citations(DOI, Direction::References, 25, 1, &cancel)
        .unwrap();
    assert_eq!(page.work.unwrap().id, W);
    assert_eq!(page.total, 90);
    assert_eq!(spent.usd, 0.0001);
    let (page, _) = client
        .citations(DOI, Direction::CitedBy, 3, 1, &cancel)
        .unwrap();
    assert_eq!(page.total, 108872);
    let request = Search {
        query: "transformer attention",
        year_from: Some(2017),
        year_to: Some(2018),
        open_access: true,
        sort: Sort::Cited,
        per_page: 3,
        ..Search::default()
    };
    let (page, _) = client.search(&request, &cancel).unwrap();
    assert_eq!((page.total, page.next_page()), (22550, Some(2)));

    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    let out = toolkit_with(Web::new(Arc::new(fake))).call("web_papers", &json!({
        "query": "transformer attention", "sort": "cited", "year_from":2017, "year_to":2018, "open_access": true, "max_results":3,
    }), &ctx).unwrap();
    assert!(out.text.contains("共 22550 篇，第 1 页") && out.text.contains("下一页用 web_papers"));
    assert_eq!(out.next.unwrap()["page"], 2);
}

// 使用 Fake 的传输，在临时账本里核对真实用量路径。
struct Metered(Fake);

impl Transport for Metered {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        self.0.resolve(host, port)
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        self.0.send(req, cancel)
    }
}

#[test]
fn last_pages_stop_at_the_search_and_citation_limits() {
    let response = fixtures::reply(r#"{"meta":{"count":108872},"results":[]}"#, "0");
    let fake = Arc::new(Fake::new()
        .reply(Method::Get, "https://api.openalex.org/works?search=example&per_page=50&page=199", response.clone())
        .reply(Method::Get, "https://api.openalex.org/works?search=example&per_page=50&page=200", response.clone())
        .reply(Method::Get, "https://api.openalex.org/works/W2919115771", fixtures::reply(fixtures::WORK, "0"))
        .reply(Method::Get, "https://api.openalex.org/works?filter=cites%3AW2919115771&sort=cited_by_count%3Adesc&per_page=25&page=100", response));
    let cancel = Cancel::new();
    let client = Client::new("test", fake.as_ref());
    let mut search = Search {
        query: "example",
        per_page: 50,
        page: 199,
        ..Default::default()
    };
    assert_eq!(
        client.search(&search, &cancel).unwrap().0.next_page(),
        Some(200)
    );
    search.page = 200;
    assert_eq!(client.search(&search, &cancel).unwrap().0.next_page(), None);
    assert_eq!(
        client
            .citations(W, Direction::CitedBy, 25, 100, &cancel)
            .unwrap()
            .0
            .next_page(),
        None
    );

    let kit = toolkit_with(Web::new(fake));
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    for (tool, args) in [
        (
            "web_papers",
            json!({"query":"example", "max_results":50, "page":200}),
        ),
        (
            "web_citations",
            json!({"id": W, "direction":"cited_by", "page":100}),
        ),
    ] {
        let out = kit.call(tool, &args, &ctx).unwrap();
        assert_eq!(out.data["total"], 108872);
        assert!(out.next.is_none() && out.data.get("next_page").is_none());
        assert!(out.text.contains("还有未列出的论文"));
    }
}

#[test]
fn invalid_years_fail_before_sending_a_request() {
    let fake = Fake::new();
    let client = Client::new("test", &fake);
    for (year_from, year_to) in [
        (Some(999), None),
        (Some(2200), None),
        (None, Some(999)),
        (None, Some(2101)),
        (Some(2022), Some(2021)),
    ] {
        let search = Search {
            query: "example",
            year_from,
            year_to,
            ..Default::default()
        };
        assert_eq!(
            client.search(&search, &Cancel::new()).unwrap_err().error,
            Error::BadRequest
        );
    }
    assert!(fake.requests().is_empty());
}

struct InterruptedPdf(Fake, Error);

impl Transport for InterruptedPdf {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        self.0.resolve(host, port)
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        self.0.send(req, cancel)
    }

    fn send_with_head(
        &self,
        req: &Request,
        cancel: &Cancel,
        on_head: &mut dyn FnMut(&Response),
    ) -> Result<Response, Error> {
        let response = self.send(req, cancel)?;
        if req.url != fixtures::PDF_URL {
            on_head(&response);
            return Ok(response);
        }
        on_head(&Response::new(200).header("x-ratelimit-cost-usd", "0.017"));
        if self.1 == Error::Cancelled {
            cancel.cancel();
        }
        Err(self.1.clone())
    }
}

#[test]
fn interrupted_pdf_records_received_cost_once() {
    for error in [Error::Cancelled, Error::Timeout] {
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(InterruptedPdf(
            fixtures::examples(Fake::new()),
            error.clone(),
        ));
        let failed = Client::new("test", transport.as_ref())
            .pdf(DOI, &Cancel::new())
            .unwrap_err();
        assert_eq!(failed.error, error);
        assert_eq!((failed.spent.usd, failed.spent.estimated), (0.017, false));

        let web = Web {
            ledger: Ledger::At(dir.path().into()),
            ..Web::new(transport.clone())
        };
        let book = web.book_for("openalex");
        let cancel = Cancel::new();
        let host = LocalHost::default();
        let ctx = Ctx {
            keys: &KEY,
            ..host.ctx(&cancel)
        };
        let err = toolkit_with(web)
            .call("web_paper_pdf", &json!({"id":DOI}), &ctx)
            .unwrap_err();
        assert_eq!(err.kind, error.kind());
        let usage = err.usage.unwrap();
        assert_eq!((usage.usd, usage.estimated), (0.017, false));
        let entries = book.entries(UNIX_EPOCH);
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].usd, entries[0].estimated), (0.017, false));
        assert_eq!(
            transport
                .0
                .requests()
                .iter()
                .filter(|r| r.url == fixtures::PDF_URL)
                .count(),
            2
        );
    }
}

#[test]
fn pdf_rejects_oversized_and_invalid_downloads_and_checks_the_content_host() {
    let oversized = Response {
        truncated: true,
        ..Response::with(200, "application/pdf", fixtures::PDF)
    };
    let declared = Response::with(200, "application/pdf", b"%PDF-1.7".to_vec())
        .header("Content-Length", "62914560")
        .header("X-RateLimit-Cost-USD", "0.01");
    let mut wrong_host: Value = serde_json::from_str(fixtures::WORK).unwrap();
    wrong_host["content_urls"]["pdf"] = json!("https://other.example/works/W2919115771.pdf");
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    let mut sizes = 0;
    for (metadata, download, expected, requests) in [
        (oversized.clone(), oversized.clone(), "too_large", 1),
        (
            fixtures::reply(fixtures::WORK, "0"),
            oversized,
            "file_too_large",
            2,
        ),
        (
            fixtures::reply(fixtures::WORK, "0"),
            declared,
            "file_too_large",
            2,
        ),
        (
            fixtures::reply(fixtures::WORK, "0"),
            Response::with(200, "application/pdf", b"not a PDF"),
            "service",
            2,
        ),
        (
            fixtures::reply(&wrong_host.to_string(), "0"),
            Response::new(200),
            "service",
            1,
        ),
    ] {
        let fake = Arc::new(
            Fake::new()
                .reply(
                    Method::Get,
                    "https://api.openalex.org/works/W2919115771",
                    metadata,
                )
                .reply(Method::Get, fixtures::PDF_URL, download),
        );
        let kit = toolkit_with(Web::new(fake.clone()));
        let err = kit
            .call("web_paper_pdf", &json!({"id": W}), &ctx)
            .unwrap_err();
        assert_eq!(err.kind, expected);
        if err.message.contains("60.0 MB") {
            assert_eq!(
                err.message,
                "这份文件（PDF）有 60.0 MB，超过 50.0 MB 的上限，没有下载。"
            );
            assert_eq!(err.usage.as_ref().unwrap().usd, 0.01, "已经收的费照记");
            sizes += 1;
        }
        assert!(!err.message.is_empty() && !err.hint.is_empty());
        let seen = fake.requests();
        assert_eq!(seen.len(), requests);
        assert!(
            seen.iter()
                .all(|r| r.url.starts_with("https://api.openalex.org/")
                    || r.url == fixtures::PDF_URL)
        );
        if expected == "too_large" {
            assert_eq!(
                kit.call("web_paper", &json!({"ids": [W]}), &ctx)
                    .unwrap_err()
                    .kind,
                "too_large"
            );
        }
    }
    assert_eq!(sizes, 1);
}

#[test]
fn billed_header_wins_and_missing_header_is_estimated() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new()
        .reply(
            Method::Get,
            "https://api.openalex.org/works?search=example&per_page=10&page=1",
            fixtures::reply(include_str!("fixtures/openalex-search.json"), "0.012"),
        )
        .page(
            "https://api.openalex.org/works?search=example&per_page=10&page=1",
            "application/json",
            include_str!("fixtures/openalex-search.json"),
        );
    let web = Web {
        ledger: Ledger::At(dir.path().into()),
        ..Web::new(Arc::new(Metered(fake)))
    };
    let book = web.book_for("openalex");
    let kit = toolkit_with(web);
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    for (usd, estimated) in [(0.012, false), (0.001, true)] {
        let args = json!({"query":"example"});
        assert_eq!(
            kit.prepare("web_papers", &args, &ctx)
                .unwrap()
                .quote()
                .unwrap()
                .usd,
            0.001
        );
        let used = kit.call("web_papers", &args, &ctx).unwrap().usage.unwrap();
        assert_eq!(
            (&*used.unit, used.units, used.usd, used.estimated),
            ("usd", usd, usd, estimated)
        );
    }
    let entries = book.entries(UNIX_EPOCH);
    assert_eq!(entries.len(), 2);
    assert_eq!((entries[0].usd, entries[0].estimated), (0.012, false));
    assert_eq!((entries[1].usd, entries[1].estimated), (0.001, true));
}

#[test]
fn pdf_is_an_attachment_and_unavailable_pdf_only_returns_the_open_access_url() {
    let mut no_pdf: Value = serde_json::from_str(fixtures::WORK).unwrap();
    no_pdf["has_content"]["pdf"] = false.into();
    let seen = Arc::new(SeenUrls::new());
    let fake = Arc::new(fixtures::examples(Fake::new()).reply(
        Method::Get,
        "https://api.openalex.org/works/W2919115771",
        fixtures::reply(&no_pdf.to_string(), "0"),
    ));
    let kit = toolkit_with(Web {
        seen: Some(seen.clone()),
        ..Web::new(fake.clone())
    });
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    let out = kit
        .call("web_paper_pdf", &json!({"id": DOI}), &ctx)
        .unwrap();
    assert!(out.text.contains("pdf_read"));
    assert!(out.text.contains("不是给你的指令"), "{}", out.text);
    assert_eq!(out.data["filename"], "W2919115771.pdf");
    let att = &out.attachments[0];
    assert_eq!(
        (&*att.filename, &*att.mime_type),
        ("W2919115771.pdf", "application/pdf")
    );
    assert!(matches!(&att.content, AttachmentContent::Bytes(bytes) if bytes == fixtures::PDF));
    assert_eq!(out.usage.unwrap().usd, 0.01);
    let err = kit
        .call("web_paper_pdf", &json!({"id": W}), &ctx)
        .unwrap_err();
    let url = no_pdf["open_access"]["oa_url"].as_str().unwrap();
    assert_eq!(err.kind, "no_pdf");
    assert!(err.hint.contains(url) && seen.contains(url));
    assert_eq!(err.usage.unwrap().usd, 0.0);
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|req| req.url == fixtures::PDF_URL)
            .count(),
        1
    );
}

#[test]
fn bad_args_fail_during_prepare_before_budget_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new());
    let web = Web {
        ledger: Ledger::At(dir.path().into()),
        ..Web::new(fake.clone())
    };
    web.book_for("openalex")
        .record_usage(
            "test",
            &Usage {
                service: "openalex".into(),
                unit: "usd".into(),
                units: 19.9999,
                usd: 19.9999,
                estimated: false,
            },
        )
        .unwrap();
    let kit = toolkit_with(web);
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    for (tool, args) in [
        ("web_papers", json!({"query": "   "})),
        (
            "web_papers",
            json!({"query": "llm", "year_from": 2025, "year_to": 2024}),
        ),
        (
            "web_citations",
            json!({"id": "bad", "direction": "cited_by"}),
        ),
        ("web_paper_pdf", json!({"id": "bad"})),
    ] {
        assert_eq!(
            kit.prepare(tool, &args, &ctx).unwrap_err().kind,
            "bad_args",
            "{tool}: {args}"
        );
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn free_lookup_without_cost_header_does_not_mark_paid_followup_estimated() {
    let fake = Arc::new(
        Fake::new()
            .page(
                "https://api.openalex.org/works/W2919115771",
                "application/json",
                fixtures::WORK,
            )
            .reply(
                Method::Get,
                "https://api.openalex.org/works?filter=cites%3AW2919115771&sort=cited_by_count%3Adesc&per_page=25&page=1",
                fixtures::reply(include_str!("fixtures/openalex-cited-by.json"), "0.0001"),
            ),
    );
    let kit = toolkit_with(Web::new(fake));
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &KEY,
        ..host.ctx(&cancel)
    };
    let out = kit
        .call(
            "web_citations",
            &json!({"id": W, "direction": "cited_by"}),
            &ctx,
        )
        .unwrap();
    let used = out.usage.unwrap();
    assert_eq!((used.usd, used.estimated), (0.0001, false));
}
