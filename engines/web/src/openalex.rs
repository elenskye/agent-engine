//! OpenAlex 文献查询的同步接口。每次调用带回费用，账本由调用方决定。

use crate::search_service::{items, retry, text};
use crate::transport::{Request, Transport};
use crate::{Error, LIMITS};
use engine_core::Cancel;
use engine_core::call::Zeroizing;
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use url::Url;

pub const BASE: &str = "https://api.openalex.org";
const CONTENT_HOST: &str = "content.openalex.org";
pub(crate) const LIST_USD: f64 = 0.0001;
pub(crate) const SEARCH_USD: f64 = 0.001;
pub(crate) const PDF_USD: f64 = 0.01;
const BASIC_RESULTS: u64 = 10_000;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spent {
    pub usd: f64,
    pub estimated: bool,
}

impl Spent {
    fn finish<T>(self, result: Result<T, Error>) -> Call<T> {
        result
            .map(|value| (value, self))
            .map_err(|error| Failure { error, spent: self })
    }
}

/// 请求可能在后续步骤失败，已产生的费用仍随错误交回。
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub error: Error,
    pub spent: Spent,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for Failure {}

pub type Call<T> = Result<(T, Spent), Failure>;

#[derive(Debug, Clone, Serialize)]
pub struct Author {
    pub name: String,
    pub institutions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Work {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    pub title: String,
    pub authors: Vec<Author>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<String>,
    #[serde(rename = "abstract", skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub work_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub cited_by: u64,
    pub references: u64,
    /// 参考文献的 OpenAlex 编号（`W…`，去掉网址前缀）。只给 Rust 调用方（App 画论文间引用的线），不进工具结果
    #[serde(skip)]
    pub referenced_works: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oa_url: Option<String>,
    pub has_pdf: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(skip)]
    pdf_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Relevance,
    Cited,
    Newest,
}

impl Sort {
    fn parameter(self) -> Option<&'static str> {
        match self {
            Self::Relevance => None,
            Self::Cited => Some("cited_by_count:desc"),
            Self::Newest => Some("publication_date:desc"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Search<'a> {
    pub query: &'a str,
    pub year_from: Option<u64>,
    pub year_to: Option<u64>,
    pub open_access: bool,
    pub work_type: Option<&'a str>,
    pub sort: Sort,
    pub per_page: u64,
    pub page: u64,
}

impl Default for Search<'_> {
    fn default() -> Self {
        Self {
            query: "",
            year_from: None,
            year_to: None,
            open_access: false,
            work_type: None,
            sort: Sort::Relevance,
            per_page: 10,
            page: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    References,
    CitedBy,
}

#[derive(Debug, Default)]
pub struct Page {
    pub works: Vec<Work>,
    pub total: u64,
    pub page: u64,
    pub per_page: u64,
    /// 引用查询的中心论文。没有收录时为空，搜索也为空。
    pub work: Option<Work>,
    last_page: u64,
}

impl Page {
    pub fn next_page(&self) -> Option<u64> {
        (self.page < self.last_page && self.page.saturating_mul(self.per_page) < self.total)
            .then(|| self.page + 1)
    }
}

pub struct Client<'a> {
    key: Zeroizing<String>,
    base: &'a str,
    transport: &'a dyn Transport,
}

impl<'a> Client<'a> {
    pub fn new(key: impl Into<String>, transport: &'a dyn Transport) -> Self {
        Self {
            key: Zeroizing::new(key.into()),
            base: BASE,
            transport,
        }
    }

    /// 更换元数据服务地址，例如模拟服务；PDF 仍从 OpenAlex 内容服务取。
    pub fn with_base(mut self, base: &'a str) -> Self {
        self.base = base;
        self
    }

    pub fn work(&self, id: &str, cancel: &Cancel) -> Call<Option<Work>> {
        let mut spent = Spent::default();
        let result = self.lookup(id, &mut spent, cancel);
        spent.finish(result)
    }

    pub fn works(&self, ids: &[impl AsRef<str>], cancel: &Cancel) -> Call<Vec<Work>> {
        let mut spent = Spent::default();
        let result = (|| {
            let ids = Id::parse_list(ids)?;
            let queries = Id::lookups(&ids);
            if let [Lookup::One(id)] = queries.as_slice() {
                return Ok(self
                    .lookup_id(id, &mut spent, cancel)?
                    .into_iter()
                    .collect());
            }
            let mut works = Vec::new();
            for query in queries {
                match query {
                    Lookup::One(id) => {
                        works.extend(self.lookup_id(id, &mut spent, cancel)?);
                    }
                    Lookup::List(kind, values) => {
                        let mut url = self.works_url()?;
                        url.query_pairs_mut()
                            .append_pair("filter", &format!("{kind}:{}", values.join("|")))
                            .append_pair("per_page", "50");
                        if let Some(body) = self.json(url, LIST_USD, &mut spent, cancel)? {
                            works.extend(
                                items(&body["results"])?
                                    .map(parse_work)
                                    .collect::<Result<Vec<_>, _>>()?,
                            );
                        }
                    }
                }
            }
            let mut found = Vec::new();
            for id in &ids {
                if let Some(work) = works.iter().find(|work| id.matches(work))
                    && !found.iter().any(|w: &Work| w.id == work.id)
                {
                    found.push(work.clone());
                }
            }
            Ok(found)
        })();
        spent.finish(result)
    }

    pub fn search(&self, search: &Search<'_>, cancel: &Cancel) -> Call<Page> {
        let mut spent = Spent::default();
        let result = (|| {
            let query = search.query.trim();
            let year_from = search.year_from.unwrap_or(1000);
            let year_to = search.year_to.unwrap_or(2100);
            if query.is_empty()
                || query.chars().count() > 500
                || !(1..=50).contains(&search.per_page)
                || !(1..=200).contains(&search.page)
                || year_from < 1000
                || year_to > 2100
                || year_from > year_to
            {
                return Err(Error::BadRequest);
            }
            let mut filters = Vec::new();
            if search.year_from.is_some() || search.year_to.is_some() {
                filters.push(format!("publication_year:{year_from}-{year_to}"));
            }
            if search.open_access {
                filters.push("is_oa:true".into());
            }
            if let Some(kind) = search.work_type {
                if !matches!(
                    kind,
                    "article" | "review" | "book" | "book-chapter" | "dissertation" | "preprint"
                ) {
                    return Err(Error::BadRequest);
                }
                filters.push(format!("type:{kind}"));
            }
            let mut url = self.works_url()?;
            url.query_pairs_mut().append_pair("search", query);
            if !filters.is_empty() {
                url.query_pairs_mut()
                    .append_pair("filter", &filters.join(","));
            }
            self.page(
                url,
                Pagination {
                    sort: search.sort,
                    per_page: search.per_page,
                    page: search.page,
                    max_page: 200,
                    usd: SEARCH_USD,
                },
                &mut spent,
                cancel,
            )
        })();
        spent.finish(result)
    }

    pub fn citations(
        &self,
        id: &str,
        direction: Direction,
        per_page: u64,
        page: u64,
        cancel: &Cancel,
    ) -> Call<Page> {
        self.citations_sorted(id, direction, Sort::Cited, per_page, page, cancel)
    }

    pub fn citations_sorted(
        &self,
        id: &str,
        direction: Direction,
        sort: Sort,
        per_page: u64,
        page: u64,
        cancel: &Cancel,
    ) -> Call<Page> {
        let mut spent = Spent::default();
        let result = (|| {
            if !(1..=100).contains(&per_page) || !(1..=100).contains(&page) {
                return Err(Error::BadRequest);
            }
            let Some(work) = self.lookup(id, &mut spent, cancel)? else {
                return Ok(Page {
                    page,
                    per_page,
                    ..Page::default()
                });
            };
            let filter = match direction {
                Direction::References => "cited_by",
                Direction::CitedBy => "cites",
            };
            let mut url = self.works_url()?;
            url.query_pairs_mut()
                .append_pair("filter", &format!("{filter}:{}", work.id));
            let mut page = self.page(
                url,
                Pagination {
                    sort,
                    per_page,
                    page,
                    max_page: 100,
                    usd: LIST_USD,
                },
                &mut spent,
                cancel,
            )?;
            page.work = Some(work);
            Ok(page)
        })();
        spent.finish(result)
    }

    pub fn pdf(&self, id: &str, cancel: &Cancel) -> Call<Option<Vec<u8>>> {
        self.paper_pdf(id, cancel)
            .map(|((_, pdf), spent)| (pdf, spent))
    }

    pub(crate) fn paper_pdf(
        &self,
        id: &str,
        cancel: &Cancel,
    ) -> Call<(Option<Work>, Option<Vec<u8>>)> {
        let mut spent = Spent::default();
        let result = (|| {
            let work = self.lookup(id, &mut spent, cancel)?;
            let pdf = if let Some(work) = work.as_ref().filter(|work| work.has_pdf) {
                let url = work.pdf_url.as_deref().ok_or(Error::Service)?;
                let url = crate::check_url(url).map_err(|_| Error::Service)?;
                if url.scheme() != "https"
                    || url.host_str() != Some(CONTENT_HOST)
                    || url.port().is_some()
                    || url.path() != format!("/works/{}.pdf", work.id)
                {
                    return Err(Error::Service);
                }
                let response = self.get(url, PDF_USD, &mut spent, cancel).map_err(|e| {
                    if e == Error::TooLarge {
                        Error::FileTooLarge
                    } else {
                        e
                    }
                })?;
                response
                    .map(|bytes| {
                        if matches!(crate::sniff(&bytes, None, ""), Err(crate::Binary::Pdf)) {
                            Ok(bytes)
                        } else {
                            Err(Error::Service)
                        }
                    })
                    .transpose()?
            } else {
                None
            };
            Ok((work, pdf))
        })();
        spent.finish(result)
    }

    fn works_url(&self) -> Result<Url, Error> {
        crate::check_url(&format!("{}/works", self.base.trim_end_matches('/')))
    }

    fn lookup(&self, id: &str, spent: &mut Spent, cancel: &Cancel) -> Result<Option<Work>, Error> {
        self.lookup_id(&Id::parse(id)?, spent, cancel)
    }

    fn lookup_id(
        &self,
        id: &Id,
        spent: &mut Spent,
        cancel: &Cancel,
    ) -> Result<Option<Work>, Error> {
        let mut url = self.works_url()?;
        let path = match id.kind {
            "openalex" => id.value.clone(),
            kind => format!("{kind}:{}", id.value),
        };
        let mut segments = url.path_segments_mut().map_err(|_| Error::BadUrl)?;
        segments.extend(path.split('/'));
        drop(segments);
        self.json(url, 0.0, spent, cancel)?
            .as_ref()
            .map(parse_work)
            .transpose()
    }

    fn page(
        &self,
        mut url: Url,
        options: Pagination,
        spent: &mut Spent,
        cancel: &Cancel,
    ) -> Result<Page, Error> {
        let Pagination {
            sort,
            per_page,
            page,
            max_page,
            usd,
        } = options;
        {
            let mut params = url.query_pairs_mut();
            if let Some(sort) = sort.parameter() {
                params.append_pair("sort", sort);
            }
            params
                .append_pair("per_page", &per_page.to_string())
                .append_pair("page", &page.to_string());
        }
        let mut out = Page {
            page,
            per_page,
            last_page: max_page.min(BASIC_RESULTS / per_page),
            ..Page::default()
        };
        if let Some(body) = self.json(url, usd, spent, cancel)? {
            out.total = body["meta"]["count"].as_u64().ok_or(Error::Service)?;
            out.works = items(&body["results"])?
                .map(parse_work)
                .collect::<Result<_, _>>()?;
        }
        Ok(out)
    }

    fn json(
        &self,
        url: Url,
        estimate: f64,
        spent: &mut Spent,
        cancel: &Cancel,
    ) -> Result<Option<Value>, Error> {
        self.get(url, estimate, spent, cancel)
            .map_err(|e| match e {
                Error::OriginalTooLarge { .. } => Error::TooLarge,
                e => e,
            })?
            .map(|body| serde_json::from_slice(&body).map_err(|_| Error::Service))
            .transpose()
    }

    fn get(
        &self,
        url: Url,
        estimate: f64,
        spent: &mut Spent,
        cancel: &Cancel,
    ) -> Result<Option<Vec<u8>>, Error> {
        let key = self.key.trim();
        if key.is_empty() {
            return Err(Error::Auth);
        }
        let mut request =
            Request::get(url.as_str()).header("Authorization", format!("Bearer {key}"));
        request.max_bytes = LIMITS.max_bytes;
        retry(
            cancel,
            || {
                self.transport
                    .send_checked(&request, cancel, &mut |response| {
                        let reported = response
                            .header_value("x-ratelimit-cost-usd")
                            .and_then(|value| value.trim().parse::<f64>().ok())
                            .filter(|cost| cost.is_finite() && *cost >= 0.0);
                        if let Some(usd) = reported {
                            spent.usd += usd;
                        } else if response.status == 200 && estimate > 0.0 {
                            spent.usd += estimate;
                            spent.estimated = true;
                        }
                        match response.declared_len() {
                            Some(bytes) if response.status == 200 && bytes > request.max_bytes => {
                                Err(Error::OriginalTooLarge {
                                    what: crate::Binary::Pdf,
                                    bytes,
                                    limit: request.max_bytes,
                                })
                            }
                            _ => Ok(()),
                        }
                    })
            },
            |response| {
                cancel.check().map_err(|_| (Error::Cancelled, false))?;
                Err(match response.status {
                    200 if !response.truncated => return Ok(Some(response.body)),
                    200 => (Error::TooLarge, false),
                    400 => (Error::BadRequest, false),
                    401 | 403 => (Error::Auth, false),
                    404 => return Ok(None),
                    429 => {
                        let body: Value =
                            serde_json::from_slice(&response.body).unwrap_or_default();
                        if body["reason"] == "daily_budget"
                            || body["error"]["reason"] == "daily_budget"
                            || body["error"] == "daily_budget"
                        {
                            (Error::OpenAlexDailyBudget, false)
                        } else {
                            (Error::RateLimited, true)
                        }
                    }
                    408 | 500..=599 => (Error::Service, true),
                    _ => (Error::Service, false),
                })
            },
        )
    }
}

struct Pagination {
    sort: Sort,
    per_page: u64,
    page: u64,
    max_page: u64,
    usd: f64,
}

pub(crate) struct Id {
    kind: &'static str,
    value: String,
}

pub(crate) enum Lookup<'a> {
    One(&'a Id),
    List(&'static str, Vec<&'a str>),
}

impl Id {
    pub(crate) fn parse_list(ids: &[impl AsRef<str>]) -> Result<Vec<Self>, Error> {
        if ids.is_empty() || ids.len() > 50 {
            return Err(Error::BadRequest);
        }
        ids.iter().map(|id| Self::parse(id.as_ref())).collect()
    }

    pub(crate) fn lookups(ids: &[Self]) -> Vec<Lookup<'_>> {
        if let [id] = ids {
            return vec![Lookup::One(id)];
        }
        let mut queries = Vec::new();
        for kind in ["doi", "openalex", "pmid"] {
            let mut grouped: Vec<&Self> = Vec::new();
            for id in ids.iter().filter(|id| id.kind == kind) {
                if id.value.contains([',', '|']) {
                    queries.push(Lookup::One(id));
                } else if !grouped.iter().any(|seen| seen.value == id.value) {
                    grouped.push(id);
                }
            }
            match grouped.as_slice() {
                [] => {}
                [only] => queries.push(Lookup::One(only)),
                _ => queries.push(Lookup::List(
                    kind,
                    grouped.into_iter().map(|id| id.value.as_str()).collect(),
                )),
            }
        }
        queries
    }

    pub(crate) fn parse(raw: &str) -> Result<Self, Error> {
        let input = raw.trim().to_ascii_lowercase();
        let doi = input
            .strip_prefix("https://doi.org/")
            .or_else(|| input.strip_prefix("http://doi.org/"))
            .or_else(|| input.strip_prefix("doi:"))
            .unwrap_or(&input);
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (kind, value) = if let Some((prefix, suffix)) = doi.split_once('/')
            && prefix.strip_prefix("10.").is_some_and(digits)
            && !suffix.is_empty()
            && !suffix.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            ("doi", doi.into())
        } else if let Some(w) = input.strip_prefix("w").filter(|s| digits(s)) {
            ("openalex", format!("W{w}"))
        } else if let Some(pmid) = input.strip_prefix("pmid:").filter(|s| digits(s)) {
            ("pmid", pmid.into())
        } else {
            return Err(Error::BadRequest);
        };
        Ok(Self { kind, value })
    }

    pub(crate) fn matches(&self, work: &Work) -> bool {
        match self.kind {
            "doi" => work.doi.as_deref() == Some(&self.value),
            "pmid" => work.pmid.as_deref() == Some(&self.value),
            _ => work.id == self.value,
        }
    }
}

fn parse_work(value: &Value) -> Result<Work, Error> {
    let field = |v: &Value| text(v).map(str::to_owned);
    let id = text(&value["id"]).ok_or(Error::Service)?;
    let id = Id::parse(id.strip_prefix("https://openalex.org/").unwrap_or(id))
        .ok()
        .filter(|id| id.kind == "openalex")
        .ok_or(Error::Service)?
        .value;
    let biblio = &value["biblio"];
    let pages = match (text(&biblio["first_page"]), text(&biblio["last_page"])) {
        (Some(first), Some(last)) if first != last => Some(format!("{first}-{last}")),
        (first, last) => first.or(last).map(str::to_owned),
    };
    let abstract_text = value["abstract_inverted_index"]
        .as_object()
        .and_then(|index| {
            let mut words = Vec::new();
            for (word, positions) in index {
                words.extend(
                    positions
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                        .map(|position| (position, word.as_str())),
                );
            }
            words.sort_unstable();
            (!words.is_empty()).then(|| {
                words
                    .into_iter()
                    .map(|(_, word)| word)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        });
    let authors = value["authorships"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = field(&entry["author"]["display_name"])?;
            let institutions = entry["institutions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| field(&i["display_name"]))
                .collect();
            Some(Author { name, institutions })
        })
        .collect();
    let pmid = text(&value["ids"]["pmid"])
        .map(|s| s.trim_end_matches('/').rsplit('/').next().unwrap_or(s))
        .map(str::to_owned);
    Ok(Work {
        id,
        doi: text(&value["doi"])
            .and_then(|s| Id::parse(s).ok())
            .filter(|id| id.kind == "doi")
            .map(|id| id.value),
        title: text(&value["title"])
            .or_else(|| text(&value["display_name"]))
            .unwrap_or_default()
            .into(),
        authors,
        year: value["publication_year"].as_u64(),
        venue: field(&value["primary_location"]["source"]["display_name"]),
        volume: field(&biblio["volume"]),
        issue: field(&biblio["issue"]),
        pages,
        abstract_text,
        work_type: field(&value["type"]),
        language: field(&value["language"]),
        cited_by: value["cited_by_count"].as_u64().unwrap_or_default(),
        references: value["referenced_works_count"].as_u64().unwrap_or_default(),
        referenced_works: value["referenced_works"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| text(w))
            .map(|w| {
                w.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(w)
                    .to_owned()
            })
            .filter(|w| {
                w.len() > 1 && w.starts_with('W') && w[1..].bytes().all(|b| b.is_ascii_digit())
            })
            .fold(Vec::new(), |mut all, w| {
                if !all.contains(&w) {
                    all.push(w);
                }
                all
            }),
        oa_url: field(&value["open_access"]["oa_url"]),
        has_pdf: value["has_content"]["pdf"] == true,
        pmid,
        topic: field(&value["primary_topic"]["display_name"]),
        pdf_url: field(&value["content_urls"]["pdf"]),
    })
}
