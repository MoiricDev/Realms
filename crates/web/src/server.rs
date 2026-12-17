use crate::{
    atlas_page::{self, AtlasQuery},
    islands::StudioIsland,
};
use axum::{
    Router,
    extract::{Form, Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use leptos::{
    config::LeptosOptions,
    hydration::{AutoReload, HydrationScripts},
    prelude::*,
};
use realms_app::*;
use realms_app::{Error, Result};
use realms_ui_model::StudioData;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Clone)]
struct WebState {
    service: Arc<dyn Service>,
    options: LeptosOptions,
    stylesheet: &'static str,
}

/// Browser-facing routes. The caller must apply its same-origin mutation policy to this router.
pub fn router(service: Arc<dyn Service>, options: LeptosOptions) -> Router {
    let stylesheet = if std::path::Path::new(&*options.site_root)
        .join(&*options.site_pkg_dir)
        .join("realms.css")
        .is_file()
    {
        "/pkg/realms.css"
    } else {
        "/style/app.css"
    };
    Router::new()
        .route("/", get(library))
        .route("/library", get(library))
        .route("/read/{book}", get(reader))
        .route("/archive", get(archive))
        .route("/curators", get(curators))
        .route("/studio", get(studio))
        .route("/atlas", get(atlas))
        .route(
            "/style/app.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../style/app.css"),
                )
            }),
        )
        .route("/actions/theme", post(theme))
        .route("/actions/resume", post(resume))
        .route("/actions/bookmark", post(bookmark))
        .route("/actions/note", post(note))
        .route("/actions/delete-note", post(delete_note))
        .route("/actions/draft", post(draft))
        .route("/actions/delete-draft", post(delete_draft))
        .route("/actions/publish", post(publish))
        .route("/actions/export", post(export))
        .with_state(WebState {
            service: service.clone(),
            options,
            stylesheet,
        })
        .merge(crate::transfer::router(service))
}

/// Strictly read-only browser routes for `--exposure public-internet`.
/// Omits `/studio`, `/transfer`, and all `/actions/*` mutation endpoints.
pub fn public_readonly_router(service: Arc<dyn Service>, options: LeptosOptions) -> Router {
    let stylesheet = if std::path::Path::new(&*options.site_root)
        .join(&*options.site_pkg_dir)
        .join("realms.css")
        .is_file()
    {
        "/pkg/realms.css"
    } else {
        "/style/app.css"
    };
    Router::new()
        .route("/", get(library))
        .route("/library", get(library))
        .route("/read/{book}", get(reader))
        .route("/archive", get(archive))
        .route("/curators", get(curators))
        .route("/atlas", get(atlas))
        .route(
            "/style/app.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../style/app.css"),
                )
            }),
        )
        .with_state(WebState {
            service,
            options,
            stylesheet,
        })
}
fn page_request() -> ListRequest {
    ListRequest {
        after: None,
        limit: 100,
    }
}
fn theme_name(t: Theme) -> &'static str {
    match t {
        Theme::Editorial => "editorial",
        Theme::Nocturne => "nocturne",
        Theme::Academia => "academia",
        Theme::Precision => "precision",
    }
}
fn error(e: Error) -> Response {
    let status = match e {
        Error::Missing(_) => StatusCode::NOT_FOUND,
        Error::Invalid(_) => StatusCode::BAD_REQUEST,
        Error::Conflict(_) => StatusCode::CONFLICT,
        Error::Busy => StatusCode::SERVICE_UNAVAILABLE,
        Error::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, format!("Realms: {e}")).into_response()
}
type WebResult = Result<Response>;
fn shell(
    state: &WebState,
    prefs: Preferences,
    active: &'static str,
    body: String,
    page_title: Option<String>,
) -> Response {
    let title = format!(
        "{} | Realms",
        page_title.unwrap_or_else(|| active.to_string())
    );
    let reader_link = prefs
        .current_passage
        .as_ref()
        .map(|p| {
            format!(
                "/read/{}?edition={}&chapter={}",
                p.monograph_id, p.edition_id, p.chapter
            )
        })
        .unwrap_or_else(|| "/library".to_string());
    let options = state.options.clone();
    let html = view! { <!DOCTYPE html><html lang="en" data-theme=theme_name(prefs.theme)><head><meta charset="utf-8"/><meta name="viewport" content="width=device-width, initial-scale=1"/><title>{title}</title><meta name="description" content="Realms is a programmable knowledge platform in which human and artificial intelligences compose, investigate, connect and publish living Monographs over an interconnected, versioned and attributable body of information."/><meta name="theme-color" content="#f7f6f1"/><meta property="og:type" content="website"/><meta property="og:site_name" content="Realms"/><meta property="og:title" content="Realms"/><meta property="og:description" content="Realms is a programmable knowledge platform in which human and artificial intelligences compose, investigate, connect and publish living Monographs over an interconnected, versioned and attributable body of information."/><link rel="icon" type="image/svg+xml" href="/realms-mark.svg"/><link rel="stylesheet" href=state.stylesheet/><AutoReload options=options.clone()/>{matches!(active, "Atlas" | "Studio").then(|| view! { <HydrationScripts options=options islands=true/> })}</head><body>
      <nav class="site-nav" aria-label="Main navigation"><a class="brand" href="/library"><span class="brand-mark" aria-hidden="true"></span>"Realms"</a>
      {[("Library","/library".to_string()),("Atlas","/atlas".to_string()),("Reader",reader_link),("Studio","/studio".to_string()),("Archive","/archive".to_string()),("Curators","/curators".to_string())].into_iter().map(|(label, href)| view!{ <a href=href aria-current=(label == active).then_some("page")>{label}</a> }).collect_view()}
      <form action="/actions/theme" method="post"><label for="theme">"Theme "</label><select id="theme" name="theme">
      {["editorial","nocturne","academia","precision"].into_iter().map(|t| view!{<option value=t selected=move || theme_name(prefs.theme)==t>{t}</option>}).collect_view()}</select><button type="submit">"Apply"</button></form></nav>
      <main class="site-main" id="main" inner_html=body></main>
      </body></html> }.to_html();
    Html(html).into_response()
}
#[derive(Default, Deserialize)]
struct LibraryQuery {
    q: Option<String>,
    kind: Option<String>,
    after: Option<String>,
    curator_id: Option<String>,
}
async fn library(State(s): State<WebState>, Query(q): Query<LibraryQuery>) -> Response {
    match library_inner(s, q).await {
        Ok(r) => r,
        Err(e) => error(e),
    }
}
async fn library_inner(s: WebState, q: LibraryQuery) -> WebResult {
    let prefs = s.service.preferences().await?;
    let filter = LibraryFilter {
        curator_id: q.curator_id.clone().filter(|id| !id.is_empty()),
        query: q.q.clone().filter(|query| !query.is_empty()),
        kind: q
            .kind
            .clone()
            .filter(|x| !x.is_empty() && x != "All" && x != "Bookmarked"),
        bookmarked: (q.kind.as_deref() == Some("Bookmarked")).then_some(true),
        ..Default::default()
    };
    let list = s
        .service
        .library(
            filter,
            ListRequest {
                after: q.after,
                limit: 100,
            },
        )
        .await?;
    let resume = prefs.current_passage.clone();
    let query = q.q.unwrap_or_default();
    let kind = q.kind.unwrap_or_default();
    let curator = q.curator_id.unwrap_or_default();
    let curator_names = s
        .service
        .curators(page_request())
        .await?
        .items
        .into_iter()
        .map(|c| (c.id, c.name))
        .collect::<std::collections::HashMap<_, _>>();
    let body=view! { <header class="page-heading"><div><h1>"The library"</h1><p class="muted mt-2">"A universe of knowledge. Many perspectives."</p></div><a class="btn btn-primary" href="/studio">"New monograph"</a></header>
      {resume.map(|r| view! { <section class="resume-panel"><div><p class="eyebrow">"Continue reading"</p><p>{r.monograph_id.clone()}</p></div><a class="btn" href=format!("/read/{}?edition={}&chapter={}",r.monograph_id,r.edition_id,r.chapter)>"Resume reading"</a></section> })}
      <form class="library-tools" method="get" action="/library"><label class="search-box">"Search "<input type="search" name="q" value=query.clone() placeholder="Search titles, subjects, or curators"/></label><label>"Category "<select name="kind">{["All","Engineering","Research","Science","Bookmarked"].into_iter().map(|x| view!{<option selected=kind==x>{x}</option>}).collect_view()}</select></label><button class="btn" type="submit">"Search"</button></form>
      <section><div class="section-line"><h2>"Monographs"</h2><span class="muted text-sm">{format!("{} works",list.items.len())}</span></div><div class="book-grid">{list.items.into_iter().map(|b| view!{<article class="book-card"><a href=format!("/read/{}",b.id)><div class="book-cover" style=format!("background:{};color:{}",b.color,b.ink)><div inner_html=crate::art::cover(b.cover as u8)></div></div><div class="book-meta"><span class="eyebrow">{b.kind}</span><span class=format!("badge badge-{}", b.visibility.as_str())>{b.visibility.badge()}</span><h3>{b.title}</h3><p class="muted">{b.subtitle}</p><p class="byline">{curator_names.get(&b.curator_id).cloned().unwrap_or(b.curator_id)}</p></div></a></article>}).collect_view()}</div>{list.next_after.map(|a|view!{<form method="get" action="/library"><input type="hidden" name="after" value=a/><input type="hidden" name="q" value=query/><input type="hidden" name="kind" value=kind/><input type="hidden" name="curator_id" value=curator/><button class="btn">"More works"</button></form>})}</section> }.to_html();
    Ok(shell(&s, prefs, "Library", body, None))
}
#[derive(Default, Deserialize)]
struct ReaderQuery {
    edition: Option<String>,
    chapter: Option<u32>,
    lens: Option<String>,
    evidence_after: Option<i64>,
}
async fn reader(
    State(s): State<WebState>,
    Path(book): Path<String>,
    Query(q): Query<ReaderQuery>,
) -> Response {
    match reader_inner(s, book, q).await {
        Ok(r) => r,
        Err(e) => error(e),
    }
}
async fn reader_inner(s: WebState, book: String, q: ReaderQuery) -> WebResult {
    let prefs = s.service.preferences().await?;
    let m = s.service.monograph(book.clone()).await?;
    let edition = q
        .edition
        .or(m.head)
        .ok_or_else(|| Error::Missing("No published edition".into()))?;
    let chapter = q.chapter.unwrap_or(0);
    let start = (chapter / 100) * 100;
    let chapter_page = s
        .service
        .chapters(
            book.clone(),
            edition.clone(),
            ChapterRequest {
                after: start.checked_sub(1),
                limit: 100,
            },
        )
        .await?;
    let has_next_page = chapter_page.next_after.is_some();
    let chapters = chapter_page.items;
    let has_next = chapters.last().is_some_and(|entry| entry.ordinal > chapter) || has_next_page;
    let passage = PassageRef {
        monograph_id: book.clone(),
        edition_id: edition.clone(),
        chapter,
    };
    let current = s.service.passage(passage.clone()).await?.chapter;
    let notes = s
        .service
        .notes(passage.clone(), page_request())
        .await?
        .items;
    let bookmarked = s
        .service
        .bookmarks(page_request())
        .await?
        .items
        .contains(&book);
    let comparisons = s
        .service
        .passage_comparisons(passage.clone(), page_request())
        .await?
        .items;
    let mut resolved = Vec::new();
    for comparison in comparisons {
        let mut passages = Vec::new();
        for r in &comparison.passages {
            passages.push(s.service.passage(r.clone()).await?);
        }
        resolved.push((comparison, passages));
    }
    let lens = q.lens.unwrap_or_else(|| "editorial".into());
    let evidence_page = if lens == "evidence" {
        Some(
            s.service
                .edition_evidence(
                    book.clone(),
                    edition.clone(),
                    EvidenceRequest {
                        after: q.evidence_after,
                        limit: 25,
                    },
                )
                .await?,
        )
    } else {
        None
    };
    let related = s
        .service
        .related_works(passage.clone(), page_request())
        .await?
        .items;
    let show = lens != "minimal";
    let return_to = format!("/read/{book}?edition={edition}&chapter={chapter}");
    let page_title = format!("{} · {}", m.title, current.title);
    let body=view!{<div class="reader-top"><a class="btn" href="/library">"Library"</a><form action="/actions/bookmark" method="post"><input type="hidden" name="book" value=book.clone()/><input type="hidden" name="saved" value=if bookmarked {"false"} else {"true"}/><input type="hidden" name="return_to" value=return_to.clone()/><button class="btn">{if bookmarked {"Bookmarked"} else {"Bookmark"}}</button></form><form action="/actions/resume" method="post"><input type="hidden" name="book" value=book.clone()/><input type="hidden" name="edition" value=edition.clone()/><input type="hidden" name="chapter" value=chapter.to_string()/><button class="btn">"Save reading position"</button></form><a class="btn" href="/archive">{format!("Edition {edition}")}</a><a class="btn" href=format!("/atlas?book={book}&edition={edition}")>"View in atlas"</a></div>
 <section class="reader-hero"><div><p class="eyebrow">"Monograph"</p><span class=format!("badge badge-{}", m.visibility.as_str())>{m.visibility.badge()}</span><h1>{m.title}</h1><p class="muted">{format!("Edition {edition}")}</p></div></section><div class="reader-grid"><aside class="toc" aria-label="Reading controls"><p class="eyebrow">"Contents"</p>{chapters.into_iter().map(|c|view!{<a class="toc-item" aria-current=(c.ordinal==chapter).then_some("location") href=format!("/read/{book}?edition={edition}&chapter={}&lens={lens}",c.ordinal)>{format!("{} {}",c.ordinal+1,c.chapter.title)}</a>}).collect_view()}
 <p class="eyebrow mt-6">"Reading lens"</p><div class="lens-list">{["editorial","semantic","evidence","minimal"].into_iter().map(|l|view!{<a class="chip" href=format!("/read/{book}?edition={edition}&chapter={chapter}&lens={l}") aria-current=(lens==l).then_some("true")>{l}</a>}).collect_view()}</div></aside>
 <article class="reading-paper" data-testid="reader"><p class="eyebrow">{format!("Chapter {}",chapter+1)}</p><h2>{current.title}</h2><div class="prose-copy">{current.body.into_iter().map(|p|view!{<p>{p}</p>}).collect_view()}</div>
 {evidence_page.map(|page|view!{<section class="transclusion"><h3>"Evidence"</h3>{page.items.into_iter().map(|item| { let e=item.evidence; view!{<p>{e.content} " " {e.source_uri.filter(|uri|uri.starts_with("https://") || uri.starts_with("http://")).map(|uri|view!{<a href=uri>"Source"</a>})}</p>} }).collect_view()}{page.next_after.map(|after|view!{<a href=format!("/read/{book}?edition={edition}&chapter={chapter}&lens=evidence&evidence_after={after}")>"More evidence"</a>})}</section>})}{(lens=="semantic").then(||view!{<section class="transclusion"><h3>"Related works"</h3>{related.into_iter().map(|r|view!{<p><a href=format!("/read/{}",r.id)>{r.title}</a></p>}).collect_view()}</section>})}
 {show.then(||view!{<div>{resolved.into_iter().map(|(c,ps)|view!{<section class="transclusion"><p class="eyebrow">{format!("Shared field note · Revision {}",c.revision)}</p><p>{c.text}</p><details><summary data-testid="compare-link">"Compare passages"</summary><div class="passage-pair" data-testid="comparison">{ps.into_iter().map(|p|view!{<figure><figcaption>{format!("{} · Edition {} · {}",p.reference.monograph_id,p.reference.edition_id,p.chapter.title)}</figcaption><blockquote>{p.chapter.body.join(" ")}</blockquote></figure>}).collect_view()}</div></details></section>}).collect_view()}</div>})}<nav class="chapter-controls" aria-label="Chapter navigation">{(chapter>0).then(||view!{<a class="btn" href=format!("/read/{book}?edition={edition}&chapter={}",chapter-1)>"Previous"</a>})}{has_next.then(||view!{<a class="btn" href=format!("/read/{book}?edition={edition}&chapter={}",chapter+1)>"Next chapter"</a>})}</nav></article>
 {show.then(||view!{<aside class="marginalia" aria-label="Annotations"><p class="eyebrow">"Marginalia"</p>{notes.into_iter().map(|n|view!{<div class="annotation"><p>{n.text}</p><form action="/actions/delete-note" method="post"><input type="hidden" name="id" value=n.id/><input type="hidden" name="return_to" value=return_to.clone()/><button type="submit">"Remove"</button></form></div>}).collect_view()}<form class="form-stack" action="/actions/note" method="post"><input type="hidden" name="book" value=book.clone()/><input type="hidden" name="edition" value=edition.clone()/><input type="hidden" name="chapter" value=chapter.to_string()/><label for="annotation">"New annotation"</label><textarea id="annotation" name="text" required maxlength="2000"></textarea><button class="btn" data-testid="note-save">"Add annotation"</button></form></aside>})}</div>}.to_html();
    Ok(shell(&s, prefs, "Reader", body, Some(page_title)))
}
#[derive(Default, Deserialize)]
struct ArchiveQuery {
    book: Option<String>,
    after: Option<String>,
}
async fn archive(State(s): State<WebState>, Query(q): Query<ArchiveQuery>) -> Response {
    match archive_inner(s, q).await {
        Ok(r) => r,
        Err(e) => error(e),
    }
}
async fn archive_inner(s: WebState, q: ArchiveQuery) -> WebResult {
    let prefs = s.service.preferences().await?;
    let mut entries = Vec::new();
    let mut more_books = None;
    if let Some(book) = q.book {
        let item = s.service.monograph(book.clone()).await?;
        let editions = s
            .service
            .editions(
                book.clone(),
                ListRequest {
                    after: q.after,
                    limit: 100,
                },
            )
            .await?;
        entries.push((book, item.title, editions));
    } else {
        let page = s
            .service
            .library(
                LibraryFilter::default(),
                ListRequest {
                    after: q.after,
                    limit: 30,
                },
            )
            .await?;
        more_books = page.next_after;
        for item in page.items {
            let editions = s
                .service
                .editions(
                    item.id.clone(),
                    ListRequest {
                        after: None,
                        limit: 30,
                    },
                )
                .await?;
            entries.push((item.id, item.title, editions));
        }
    }
    let body=view!{<header class="page-heading"><div><h1>"The archive"</h1><p class="muted">"Explore earlier editions and how knowledge changes."</p></div></header><div class="archive-list">{entries.into_iter().map(|(id,title,editions)|view!{<section class="archive-card"><h2>{title}</h2>{editions.items.into_iter().map(|e|view!{<p><a href=format!("/read/{}?edition={}",e.monograph_id,e.id)>{format!("Edition {}",e.id)}</a></p>}).collect_view()}{editions.next_after.map(|after|view!{<a href=format!("/archive?book={id}&after={after}")>"More editions"</a>})}</section>}).collect_view()}</div>{more_books.map(|after|view!{<a href=format!("/archive?after={after}")>"More works"</a>})}<p><a href="/archive">"All works"</a></p>}.to_html();
    Ok(shell(&s, prefs, "Archive", body, None))
}
async fn curators(State(s): State<WebState>) -> Response {
    match curators_inner(s).await {
        Ok(r) => r,
        Err(e) => error(e),
    }
}
async fn curators_inner(s: WebState) -> WebResult {
    let prefs = s.service.preferences().await?;
    let curators = s.service.curators(page_request()).await?.items;
    let body=view!{<header class="page-heading"><div><h1>"The curators"</h1><p class="muted">"Meet the people shaping this library."</p></div></header><div class="curator-grid">{curators.into_iter().map(|c|view!{<article class="curator-card"><h2>{c.name}</h2><p>{c.description}</p><a href=format!("/library?curator_id={}",c.id)>"Explore works"</a></article>}).collect_view()}</div>}.to_html();
    Ok(shell(&s, prefs, "Curators", body, None))
}
async fn atlas(State(s): State<WebState>, Query(q): Query<AtlasQuery>) -> Response {
    let result = async {
        let prefs = s.service.preferences().await?;
        let body = atlas_page::render_atlas(s.service.as_ref(), &prefs, q).await?;
        Ok(shell(&s, prefs, "Atlas", body, None))
    }
    .await;
    result.unwrap_or_else(error)
}
#[derive(Default, Deserialize)]
struct StudioQuery {
    id: Option<String>,
    subject: Option<String>,
    topics_after: Option<String>,
    drafts_after: Option<String>,
}
async fn studio(State(s): State<WebState>, Query(q): Query<StudioQuery>) -> Response {
    match studio_inner(s, q).await {
        Ok(r) => r,
        Err(e) => error(e),
    }
}
async fn studio_inner(s: WebState, q: StudioQuery) -> WebResult {
    let prefs = s.service.preferences().await?;
    let drafts_page = s
        .service
        .drafts(ListRequest {
            after: q.drafts_after.clone(),
            limit: 100,
        })
        .await?;
    let drafts = drafts_page.items;
    let selected = match q.id.as_ref() {
        Some(id) => Some(s.service.draft(id.clone()).await?),
        None => None,
    };
    let saved = selected.is_some();
    let selected = selected.unwrap_or_else(|| Draft {
        id: new_id("draft"),
        title: String::new(),
        summary: String::new(),
        subjects: Vec::new(),
    });
    let mut subjects = selected.subjects;
    if let Some(subject) = q.subject {
        s.service.atlas_topic(subject.clone()).await?;
        if !subjects.contains(&subject) {
            subjects.push(subject);
        }
    }
    let (nodes, edges, next_topics) =
        atlas_page::studio_graph(s.service.as_ref(), &subjects, q.topics_after.clone()).await?;
    let selected_id = selected.id.clone();
    let has_previous_topics = q.topics_after.is_some();
    let expected_head = match s.service.monograph(selected.id.clone()).await {
        Ok(book) => book.head,
        Err(Error::Missing(_)) => None,
        Err(e) => return Err(e),
    };
    let data = serde_json::to_string(&StudioData {
        id: selected.id,
        edition_id: new_id("edition"),
        saved,
        title: selected.title,
        summary: selected.summary,
        selected: subjects,
        nodes,
        edges,
        expected_head,
    })
    .map_err(|_| Error::Internal)?;
    let body=view!{<header class="page-heading"><h1>"The studio"</h1></header><section><h2>"Your drafts"</h2>{drafts.into_iter().map(|d|view!{<p><a href=format!("/studio?id={}",d.id)>{d.title}</a></p>}).collect_view()}{drafts_page.next_after.map(|after|view!{<a href=format!("/studio?drafts_after={after}")>"More drafts"</a>})}{q.drafts_after.is_some().then(||view!{<a href="/studio">"First drafts"</a>})}</section><StudioIsland data=data/><p>"Save changes before changing concept pages."</p>{(saved && has_previous_topics).then(||view!{<a href=format!("/studio?id={selected_id}")>"First concepts"</a>})}{next_topics.filter(|_|saved).map(|after|view!{<a href=format!("/studio?id={selected_id}&topics_after={after}")>"Next concepts"</a>})}<p><a href="/transfer">"Import previous browser data"</a></p>}.to_html();
    Ok(shell(&s, prefs, "Studio", body, None))
}
fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}
fn safe_return(s: &str) -> &str {
    if s.starts_with('/')
        && !s.starts_with("//")
        && !s.contains('\\')
        && !s.contains('\n')
        && !s.contains('\r')
    {
        s
    } else {
        "/library"
    }
}
#[derive(Deserialize)]
struct ThemeForm {
    theme: String,
}
async fn theme(State(s): State<WebState>, Form(f): Form<ThemeForm>) -> Response {
    let result = async {
        let mut p = s.service.preferences().await?;
        p.theme = match f.theme.as_str() {
            "editorial" => Theme::Editorial,
            "nocturne" => Theme::Nocturne,
            "academia" => Theme::Academia,
            "precision" => Theme::Precision,
            _ => return Err(Error::Invalid("Unknown theme".into())),
        };
        s.service.save_preferences(p).await?;
        Ok(Redirect::to("/library").into_response())
    }
    .await;
    result.unwrap_or_else(error)
}
#[derive(Deserialize)]
struct BookmarkForm {
    book: String,
    saved: bool,
    return_to: String,
}
async fn bookmark(State(s): State<WebState>, Form(f): Form<BookmarkForm>) -> Response {
    match s.service.set_bookmark(f.book, f.saved).await {
        Ok(()) => Redirect::to(safe_return(&f.return_to)).into_response(),
        Err(e) => error(e),
    }
}
#[derive(Deserialize)]
struct NoteForm {
    book: String,
    edition: String,
    chapter: u32,
    text: String,
}
async fn note(State(s): State<WebState>, Form(f): Form<NoteForm>) -> Response {
    let location = format!(
        "/read/{}?edition={}&chapter={}",
        f.book, f.edition, f.chapter
    );
    let n = Note {
        id: new_id("note"),
        passage: PassageRef {
            monograph_id: f.book,
            edition_id: f.edition,
            chapter: f.chapter,
        },
        text: f.text,
    };
    match s.service.save_note(n).await {
        Ok(_) => Redirect::to(&location).into_response(),
        Err(e) => error(e),
    }
}
#[derive(Deserialize)]
struct DeleteForm {
    id: String,
    return_to: String,
}
async fn delete_note(State(s): State<WebState>, Form(f): Form<DeleteForm>) -> Response {
    match s.service.delete_note(f.id).await {
        Ok(()) => Redirect::to(safe_return(&f.return_to)).into_response(),
        Err(e) => error(e),
    }
}
#[derive(Deserialize)]
struct DraftForm {
    id: String,
    edition_id: String,
    title: String,
    summary: String,
    #[serde(default)]
    subjects: String,
    #[serde(default)]
    expected_head: Option<String>,
}
fn as_draft(f: &DraftForm) -> Draft {
    Draft {
        id: f.id.clone(),
        title: f.title.clone(),
        summary: f.summary.clone(),
        subjects: f
            .subjects
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    }
}
async fn draft(State(s): State<WebState>, Form(f): Form<DraftForm>) -> Response {
    match s.service.save_draft(as_draft(&f)).await {
        Ok(d) => Redirect::to(&format!("/studio?id={}", d.id)).into_response(),
        Err(e) => error(e),
    }
}
#[derive(Deserialize)]
struct DeleteDraftForm {
    id: String,
}
async fn delete_draft(State(s): State<WebState>, Form(f): Form<DeleteDraftForm>) -> Response {
    match s.service.delete_draft(f.id).await {
        Ok(()) => Redirect::to("/studio").into_response(),
        Err(e) => error(e),
    }
}
async fn publish(State(s): State<WebState>, Form(f): Form<DraftForm>) -> Response {
    let result = async {
        let d = as_draft(&f);
        let book = d.id.clone();
        let publication = DraftPublication {
            book: book.clone(),
            draft_id: d.id.clone(),
            expected_draft: Some(d.clone()),
            publish: Publish {
                id: f.edition_id,
                expected_head: f.expected_head.filter(|s| !s.is_empty()),
                narrative: d.summary.clone(),
                assertions: Vec::new(),
                visibility: Visibility::Private,
            },
            chapters: vec![Chapter {
                title: d.title,
                body: vec![d.summary],
            }],
        };
        let edition = s.service.publish_draft(publication).await?.edition;
        Ok(Redirect::to(&format!("/read/{book}?edition={}", edition.id)).into_response())
    }
    .await;
    result.unwrap_or_else(error)
}
fn manifest(d: &Draft) -> serde_json::Value {
    serde_json::json!({ "kind": "Monograph", "apiVersion": "realms/prototype-v1", "metadata": { "title": if d.title.is_empty() { "Untitled monograph" } else { &d.title } }, "intent": { "purpose": d.summary }, "composition": { "include": d.subjects.iter().map(|id| format!("entity:{id}")).collect::<Vec<_>>() } })
}
async fn export(Form(f): Form<DraftForm>) -> Response {
    match serde_json::to_string_pretty(&manifest(&as_draft(&f))) {
        Ok(json) => (
            [
                ("content-type", "application/json"),
                ("content-disposition", "attachment; filename=monograph.json"),
            ],
            json,
        )
            .into_response(),
        Err(_) => error(Error::Internal),
    }
}

#[derive(Deserialize)]
struct ResumeForm {
    book: String,
    edition: String,
    chapter: u32,
}
async fn resume(State(s): State<WebState>, Form(f): Form<ResumeForm>) -> Response {
    let location = format!(
        "/read/{}?edition={}&chapter={}",
        f.book, f.edition, f.chapter
    );
    let result = async {
        let passage = PassageRef {
            monograph_id: f.book,
            edition_id: f.edition,
            chapter: f.chapter,
        };
        s.service.passage(passage.clone()).await?;
        let mut prefs = s.service.preferences().await?;
        prefs.current_passage = Some(passage);
        s.service.save_preferences(prefs).await?;
        Ok(Redirect::to(&location).into_response())
    }
    .await;
    result.unwrap_or_else(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_manifest_preserves_prototype_contract() {
        let d = Draft {
            id: "draft".into(),
            title: "Study".into(),
            summary: "Explore".into(),
            subjects: vec!["a".into(), "b".into()],
        };
        assert_eq!(
            manifest(&d),
            serde_json::json!({"kind":"Monograph","apiVersion":"realms/prototype-v1","metadata":{"title":"Study"},"intent":{"purpose":"Explore"},"composition":{"include":["entity:a","entity:b"]}})
        );
    }
}
