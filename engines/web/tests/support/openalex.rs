use engine_web::Fake;
use engine_web::transport::{Method, Response};

pub const PDF_URL: &str = "https://content.openalex.org/works/W2919115771.pdf";
pub const WORK: &str = include_str!("../fixtures/openalex-work.json");
pub const PDF: &[u8] = include_bytes!("../fixtures/html/paper.pdf");

pub fn reply(body: &str, cost: &str) -> Response {
    Response::with(200, "application/json", body).header("x-ratelimit-cost-usd", cost)
}

pub fn examples(fake: Fake) -> Fake {
    fake.reply(
        Method::Get,
        "https://api.openalex.org/works/doi:10.1038/nature14539",
        reply(WORK, "0"),
    )
    .reply(
        Method::Get,
        "https://api.openalex.org/works?search=transformer+attention&filter=publication_year%3A2017-2018%2Cis_oa%3Atrue&sort=cited_by_count%3Adesc&per_page=3&page=1",
        reply(include_str!("../fixtures/openalex-search.json"), "0.001"),
    )
    .reply(
        Method::Get,
        "https://api.openalex.org/works?filter=cited_by%3AW2919115771&sort=cited_by_count%3Adesc&per_page=25&page=1",
        reply(include_str!("../fixtures/openalex-references.json"), "0.0001"),
    )
    .page(PDF_URL, "application/pdf", PDF)
}
