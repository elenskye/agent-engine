//! GitHub（`github.com/<owner>/<repo>…`）：仓库首页、目录页、文件页的 README / Markdown，issue，代码文件。
//!
//! - README、Markdown 文件：正文是渲染好的 `article.markdown-body`。
//! - issue：网页里的 JSON 数据块（`react-app.embeddedData`）有标题、状态、标签、提问和回复（`bodyHTML`），从那里拼。
//!   长的 issue 网页里只放前后几条，中间的写明缺几条、给出 GitHub 接口的网址（站主 2026-11-28 定：不另调接口）。
//! - pull request：标题、状态、分支在数据块里（`pullRequestsLayoutRoute`），对话在网页的 HTML 里：
//!   照网页的顺序拼提问、回复、代码评审的回复（写明是哪个文件）、关闭 / 合并 / 重开 / 批准；中间没放进网页的同 issue 一样写明几条、给接口网址。
//! - 代码文件：数据块里的 `rawLines` 拼成一段代码。
//! - 标题：「仓库 / 文件」（`BurntSushi/ripgrep / GUIDE.md`）；issue、PR 是「标题 · 仓库#号」，作者、日期是提问的人和时间。

use super::{BLANK, Site, SiteMeta, escape};
use crate::html::name_of;
use dom_query::{Document, NodeRef, Selection};
use serde_json::Value;
use url::Url;

pub(super) const SITE: Site = Site {
    key: "github",
    matches,
    root: &["article.markdown-body"],
    drop: &["a.anchor"],
    build: Some(build),
    meta: Some(meta),
    ..BLANK
};

/// 不是仓库的一级路径。
const RESERVED: &[&str] = &[
    "about",
    "apps",
    "codespaces",
    "collections",
    "enterprise",
    "explore",
    "features",
    "login",
    "marketplace",
    "new",
    "notifications",
    "orgs",
    "pricing",
    "pulls",
    "search",
    "settings",
    "sponsors",
    "topics",
    "trending",
    "users",
];

fn matches(u: &Url) -> bool {
    let segments = segments(u);
    u.host_str() == Some("github.com")
        && segments.len() >= 2
        && !RESERVED.contains(&segments[0].as_str())
}

fn segments(u: &Url) -> Vec<String> {
    u.path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// 网页里的 JSON 数据块。
fn embedded(doc: &Document) -> Option<Value> {
    let script = doc.select(r#"script[data-target="react-app.embeddedData"]"#);
    let text = script.nodes().first()?.text();
    serde_json::from_str(&text).ok()
}

fn issue_of(data: &Value) -> Option<&Value> {
    let issue = &data["payload"]["issueViewerRoute"]["data"]["repository"]["issue"];
    issue.is_object().then_some(issue)
}

fn pull_of(data: &Value) -> Option<&Value> {
    let pull = &data["payload"]["pullRequestsLayoutRoute"]["pullRequest"];
    pull.is_object().then_some(pull)
}

/// PR 页数据块里的「owner/repo」。
fn pull_repo(data: &Value) -> Option<String> {
    let repo = &data["payload"]["pullRequestsLayoutRoute"]["repository"];
    Some(format!(
        "{}/{}",
        repo["ownerLogin"].as_str()?,
        repo["name"].as_str()?
    ))
}

fn build(doc: &Document) -> Option<String> {
    let data = embedded(doc)?;
    if let Some(issue) = issue_of(&data) {
        return Some(issue_html(issue));
    }
    if let Some(pull) = pull_of(&data) {
        return pull_html(doc, pull, pull_repo(&data).as_deref());
    }
    // 代码文件：渲染好的 Markdown（`richText`）照 `root` 读，没有的才拼代码
    let blob = &data["payload"]["codeViewBlobLayoutRoute.StyledBlob"];
    let lines = blob["rawLines"].as_array()?;
    if data["payload"]["codeViewBlobRoute"]["richText"].is_string()
        || doc.select("article.markdown-body").exists()
    {
        return None;
    }
    let code: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
    let language = data["payload"]["codeViewBlobLayoutRoute"]["blob"]["language"]
        .as_str()
        .map(|l| format!(r#" class="language-{}""#, escape(&l.to_lowercase())))
        .unwrap_or_default();
    Some(format!(
        "<pre><code{language}>{}</code></pre>",
        escape(&code.join("\n"))
    ))
}

fn meta(doc: &Document, url: &Url) -> SiteMeta {
    let segments = segments(url);
    let repo = format!("{}/{}", segments[0], segments[1]);
    let site = Some("GitHub".to_string());
    let Some(data) = embedded(doc) else {
        return SiteMeta {
            site,
            ..SiteMeta::default()
        };
    };
    if let Some(issue) = issue_of(&data) {
        let name = issue["repository"]["nameWithOwner"]
            .as_str()
            .unwrap_or(&repo);
        let number = issue["url"]
            .as_str()
            .and_then(|u| u.rsplit('/').next())
            .unwrap_or_default();
        return SiteMeta {
            title: issue["title"]
                .as_str()
                .map(|t| format!("{t} · {name}#{number}")),
            byline: issue["author"]["login"].as_str().map(str::to_string),
            published: issue["createdAt"].as_str().map(str::to_string),
            site,
        };
    }
    if let Some(pull) = pull_of(&data) {
        let name = pull_repo(&data).unwrap_or(repo);
        return SiteMeta {
            title: pull["title"].as_str().map(|t| {
                let number = pull["number"].as_u64().unwrap_or_default();
                format!("{t} · {name}#{number}")
            }),
            byline: pull["author"]["login"].as_str().map(str::to_string),
            published: pull["createdTime"].as_str().map(str::to_string),
            site,
        };
    }
    // 只管仓库首页、文件页、目录页；提交记录这类照网页自己的标题
    if segments.len() > 2 && !matches!(segments[2].as_str(), "blob" | "tree") {
        return SiteMeta {
            site,
            ..SiteMeta::default()
        };
    }
    let payload = &data["payload"];
    // 文件页、目录页：路径；仓库首页：README 的文件名
    let path = payload["codeViewBlobLayoutRoute"]["path"]
        .as_str()
        .or_else(|| payload["codeViewLayoutRoute"]["path"].as_str())
        .filter(|p| !p.is_empty() && *p != "/")
        .or_else(|| {
            payload["codeViewRepoRoute"]["overview"]["overviewFiles"][0]["displayName"].as_str()
        });
    SiteMeta {
        title: Some(match path {
            Some(p) => format!("{repo} / {p}"),
            None => repo,
        }),
        site,
        ..SiteMeta::default()
    }
}

/// issue → HTML：状态那几行、提问、回复和关闭 / 重开，中间没放进网页的写明缺几条。
fn issue_html(issue: &Value) -> String {
    let opener = login(&issue["author"]);
    let mut out = String::from("<ul>");
    out += &format!("<li>State: {}</li>", escape(&state(issue)));
    let labels: Vec<&str> = list(&issue["labels"]["edges"])
        .iter()
        .filter_map(|e| e["node"]["name"].as_str())
        .collect();
    if !labels.is_empty() {
        out += &format!("<li>Labels: {}</li>", escape(&labels.join(", ")));
    }
    if let Some(m) = issue["milestone"]["title"].as_str() {
        out += &format!("<li>Milestone: {}</li>", escape(m));
    }
    let pulls: Vec<String> = list(&issue["linkedPullRequests"]["nodes"])
        .iter()
        .filter_map(|p| {
            let number = p["number"].as_u64()?;
            let url = p["url"].as_str()?;
            let title = p["title"].as_str().unwrap_or_default();
            let state = p["state"].as_str().unwrap_or_default().to_lowercase();
            Some(format!(
                r#"<a href="{}">#{number}</a> {} ({})"#,
                escape(url),
                escape(title),
                escape(&state)
            ))
        })
        .collect();
    if !pulls.is_empty() {
        out += &format!("<li>Pull requests: {}</li>", pulls.join("; "));
    }
    out += "</ul>";
    out += &heading(&opener, &issue["createdAt"], &[]);
    out += issue["bodyHTML"].as_str().unwrap_or_default();

    let front = list(&issue["timelineItems"]["edges"]);
    let back = list(&issue["backTimelineItems"]["edges"]);
    let total = issue["timelineItems"]["totalCount"].as_u64().unwrap_or(0) as usize;
    let mut seen = std::collections::HashSet::new();
    let mut shown = 0;
    for (i, edge) in front.iter().chain(back.iter()).enumerate() {
        if i == front.len() {
            let missing = total.saturating_sub(front.len() + back.len());
            if missing > 0 {
                out += &gap(issue, missing);
            }
        }
        let node = &edge["node"];
        if !seen.insert(node["id"].as_str().unwrap_or_default().to_string()) {
            continue;
        }
        shown += 1;
        out += &item(node, &opener);
    }
    if front.is_empty() && back.is_empty() && total > shown {
        out += &gap(issue, total);
    }
    out
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn login(actor: &Value) -> String {
    actor["login"].as_str().unwrap_or("ghost").to_string()
}

fn state(issue: &Value) -> String {
    match (issue["state"].as_str(), issue["stateReason"].as_str()) {
        (Some("OPEN"), _) => "Open".into(),
        (Some("CLOSED"), Some("COMPLETED")) => "Closed as completed".into(),
        (Some("CLOSED"), Some("NOT_PLANNED")) => "Closed as not planned".into(),
        (Some("CLOSED"), Some("DUPLICATE")) => "Closed as duplicate".into(),
        (Some("CLOSED"), _) => "Closed".into(),
        (Some(s), _) => s.to_string(),
        _ => "Unknown".into(),
    }
}

/// `2016-10-13T21:31:20Z` → `2016-10-13 21:31 UTC`。
fn time(v: &Value) -> String {
    let t = v.as_str().unwrap_or_default();
    match (t.get(..10), t.get(11..16)) {
        (Some(day), Some(clock)) if t.ends_with('Z') => format!("{day} {clock} UTC"),
        _ => t.to_string(),
    }
}

/// 每条回复的小标题：`@作者 (Owner, Author) · 时间`。
fn heading(who: &str, at: &Value, badges: &[&str]) -> String {
    let badges = if badges.is_empty() {
        String::new()
    } else {
        format!(" ({})", badges.join(", "))
    };
    format!(
        "<h2>@{}{} · {}</h2>",
        escape(who),
        escape(&badges),
        escape(&time(at))
    )
}

fn item(node: &Value, opener: &str) -> String {
    match node["__typename"].as_str() {
        Some("IssueComment") => {
            let who = login(&node["author"]);
            let mut badges = Vec::new();
            match node["authorAssociation"].as_str() {
                Some("OWNER") => badges.push("Owner"),
                Some("MEMBER") => badges.push("Member"),
                Some("COLLABORATOR") => badges.push("Collaborator"),
                _ => {}
            }
            if who == opener {
                badges.push("Author");
            }
            let mut out = heading(&who, &node["createdAt"], &badges);
            if node["isMinimized"].as_bool() == Some(true) {
                let reason = node["minimizedReason"]
                    .as_str()
                    .unwrap_or("hidden")
                    .to_lowercase()
                    .replace('_', " ");
                out += &format!("<p><i>Hidden by GitHub: {}</i></p>", escape(&reason));
            } else {
                out += node["bodyHTML"].as_str().unwrap_or_default();
            }
            out
        }
        Some("ClosedEvent") => {
            let reason = match node["stateReason"].as_str() {
                Some("COMPLETED") => " as completed",
                Some("NOT_PLANNED") => " as not planned",
                Some("DUPLICATE") => " as duplicate",
                _ => "",
            };
            let by = match (
                node["closer"]["number"].as_u64(),
                node["closer"]["url"].as_str(),
            ) {
                (Some(n), Some(url)) => format!(r#" in <a href="{}">#{n}</a>"#, escape(url)),
                _ => String::new(),
            };
            format!(
                "<p><i>@{} closed this{reason}{by} · {}</i></p>",
                escape(&login(&node["actor"])),
                escape(&time(&node["createdAt"]))
            )
        }
        Some("ReopenedEvent") => format!(
            "<p><i>@{} reopened this · {}</i></p>",
            escape(&login(&node["actor"])),
            escape(&time(&node["createdAt"]))
        ),
        _ => String::new(),
    }
}

/// PR → HTML：状态那几行，再照网页的顺序拼对话。没有一条回复（比如「Files changed」页）就交 `None`，照 `root` 读。
fn pull_html(doc: &Document, pull: &Value, repo: Option<&str>) -> Option<String> {
    let opener = login(&pull["author"]);
    let mut out = String::from("<ul>");
    out += &format!("<li>State: {}</li>", escape(&pull_state(pull)));
    if let (Some(head), Some(base)) = (pull["headBranch"].as_str(), pull["baseBranch"].as_str()) {
        out += &format!("<li>Branches: {} → {}</li>", escape(head), escape(base));
    }
    if let Some(n) = pull["commitsCount"].as_u64() {
        out += &format!("<li>Commits: {n}</li>");
    }
    out += "</ul>";
    let mut comments = 0;
    let items =
        doc.select(".timeline-comment-group, .TimelineItem-body, form.ajax-pagination-form");
    for node in items.nodes() {
        if node.has_class("timeline-comment-group") {
            // 外面那层包着里面那层，只取里面的
            if Selection::from(*node)
                .select(".timeline-comment-group")
                .exists()
            {
                continue;
            }
            out += &pull_comment(node, &opener, comments == 0);
            comments += 1;
        } else if node.has_class("ajax-pagination-form") {
            out += &pull_gap(node, repo, pull["number"].as_u64());
        } else if let Some(event) = pull_event(node) {
            out += &event;
        }
    }
    (comments > 0).then_some(out)
}

fn pull_state(pull: &Value) -> String {
    match pull["state"].as_str() {
        Some("OPEN") => "Open".into(),
        Some("CLOSED") => "Closed".into(),
        Some("MERGED") => {
            let by = pull["mergedBy"]
                .as_str()
                .or_else(|| pull["mergedBy"]["login"].as_str());
            match by {
                Some(by) => format!("Merged by @{by} · {}", time(&pull["mergedTime"])),
                None => "Merged".into(),
            }
        }
        Some(s) => s.to_string(),
        None => "Unknown".into(),
    }
}

/// 网页上作者旁边的身份；和 issue 一样只写这几种。
const ROLES: &[&str] = &["Owner", "Member", "Collaborator", "Author"];

/// 一条回复。第一条是提问，和 issue 一样小标题不写身份。
fn pull_comment(group: &NodeRef, opener: &str, first: bool) -> String {
    let sel = Selection::from(*group);
    let who = sel
        .select("a.author")
        .nodes()
        .first()
        .map(|a| a.text().trim().to_string())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "ghost".into());
    let at = Value::String(
        sel.select("relative-time")
            .attr("datetime")
            .map(|t| t.to_string())
            .unwrap_or_default(),
    );
    let mut badges: Vec<String> = Vec::new();
    for label in sel.select(".Label").nodes() {
        if label
            .ancestors(None)
            .iter()
            .any(|a| a.has_class("comment-body"))
        {
            continue;
        }
        let text = label.text().trim().to_string();
        if ROLES.contains(&text.as_str()) && !badges.contains(&text) {
            badges.push(text);
        }
    }
    if first {
        badges.clear();
    } else if who == opener && !badges.iter().any(|b| b == "Author") {
        badges.push("Author".into());
    }
    let badges: Vec<&str> = badges.iter().map(String::as_str).collect();
    let mut out = heading(&who, &at, &badges);
    let thread = group
        .ancestors(None)
        .into_iter()
        .find(|a| name_of(a) == "review-thread-collapsible");
    if let Some(thread) = thread {
        let path = Selection::from(thread).select("a.text-mono").text();
        if !path.trim().is_empty() {
            out += &format!("<p><i>Review comment on {}</i></p>", escape(path.trim()));
        }
    }
    match sel.select(".comment-body").nodes().first() {
        Some(body) => out += &body.inner_html(),
        None => out += "<p><i>Hidden by GitHub</i></p>",
    }
    out
}

/// 关闭、合并、重开、批准、要求修改：留一行。别的事件（提到、加标签、推提交）不留。
fn pull_event(body: &NodeRef) -> Option<String> {
    const KEPT: &[&str] = &[
        "closed this",
        "merged commit",
        "reopened this",
        "approved these changes",
        "requested changes",
    ];
    let sel = Selection::from(*body);
    if sel
        .select(".timeline-comment-group, review-thread-collapsible")
        .exists()
    {
        return None;
    }
    let text = collapse(&body.text());
    if !KEPT.iter().any(|k| text.contains(k)) {
        return None;
    }
    // 网页上的日期（「Jan 23, 2019」）换成时间
    let shown = collapse(&sel.select("relative-time").text());
    let mut text = if shown.is_empty() {
        text
    } else {
        collapse(&text.replace(&shown, " "))
    };
    let actor = collapse(&sel.select("a.author").text());
    if !actor.is_empty() && text.starts_with(&actor) {
        text = format!("@{text}");
    }
    let at = sel.select("relative-time").attr("datetime");
    Some(match at {
        Some(at) => format!(
            "<p><i>{} · {}</i></p>",
            escape(&text),
            escape(&time(&Value::String(at.to_string())))
        ),
        None => format!("<p><i>{}</i></p>", escape(&text)),
    })
}

/// 「697 hidden items」：写明几条，给出接口的网址（回复、代码评审的回复）。
fn pull_gap(form: &NodeRef, repo: Option<&str>, number: Option<u64>) -> String {
    let count = collapse(&form.text())
        .split(' ')
        .next()
        .and_then(|n| n.replace(',', "").parse::<u64>().ok());
    let what = match count {
        Some(n) => format!("{n} more items"),
        None => "More items".into(),
    };
    let link = match (repo, number) {
        (Some(repo), Some(n)) => {
            let api = format!("https://api.github.com/repos/{repo}");
            format!(
                r#" All comments: <a href="{}">GitHub API</a>; review comments: <a href="{}">GitHub API</a>."#,
                escape(&format!("{api}/issues/{n}/comments?per_page=100")),
                escape(&format!("{api}/pulls/{n}/comments?per_page=100"))
            )
        }
        _ => String::new(),
    };
    format!(
        "<p><i>{what} (comments, reviews and events) are not in this page; GitHub loads them on demand.{link}</i></p>"
    )
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 网页里没放的那几条：写明几条，给出接口的网址（全部回复，不含事件）。
fn gap(issue: &Value, missing: usize) -> String {
    let api = issue["url"].as_str().and_then(|u| {
        let rest = u.strip_prefix("https://github.com/")?;
        Some(format!(
            "https://api.github.com/repos/{rest}/comments?per_page=100"
        ))
    });
    let link = api
        .map(|a| format!(r#" All comments: <a href="{}">GitHub API</a>"#, escape(&a)))
        .unwrap_or_default();
    format!(
        "<p><i>{missing} more items (comments and events) are not in this page; GitHub loads them on demand.{link}</i></p>"
    )
}
