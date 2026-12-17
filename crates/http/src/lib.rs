//! JSON HTTP adapter for the shared application service.
mod origin;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Path, Query, Request, State},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
pub use origin::{bearer_auth_guard, public_readonly_guard, same_origin_guard};
use realms_app::*;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::sync::Arc;

pub type SharedService = Arc<dyn Service>;
fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({"error":{"code":code,"message":message}})),
    )
        .into_response()
}
struct ApiError(Error);
impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        Self(e)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match self.0 {
            Error::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            Error::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Error::Missing(_) => (StatusCode::NOT_FOUND, "not_found"),
            Error::Busy => (StatusCode::SERVICE_UNAVAILABLE, "busy"),
            Error::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        failure(status, code, &self.0.to_string())
    }
}
type ApiResult<T> = std::result::Result<T, ApiError>;
struct Input<T>(T);
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Input<T> {
    type Rejection = Response;
    async fn from_request(req: Request, state: &S) -> std::result::Result<Self, Response> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(x)| Self(x))
            .map_err(|err| failure(err.status(), "invalid_body", &err.body_text()))
    }
}
struct ApiQuery<T>(T);
impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for ApiQuery<T> {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> std::result::Result<Self, Response> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| Self(value))
            .map_err(|error| failure(error.status(), "invalid_query", &error.body_text()))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
    after: Option<String>,
    limit: Option<u16>,
}
impl Listing {
    fn request(self) -> ListRequest {
        ListRequest {
            after: self.after,
            limit: self.limit.unwrap_or(25),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LibraryQuery {
    after: Option<String>,
    limit: Option<u16>,
    query: Option<String>,
    curator_id: Option<String>,
    subject_id: Option<String>,
    kind: Option<String>,
    bookmarked: Option<bool>,
}

/// Router has no custom fallback, so it can be merged with the SSR router.
/// Apply `same_origin_guard` to the merged router too to protect form actions.
pub fn router(service: SharedService) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/v1/entities", post(create_entity))
        .route("/v1/entities/{id}", get(entity))
        .route("/v1/evidence", post(create_evidence))
        .route("/v1/evidence/{id}", get(evidence))
        .route("/v1/assertions", post(create_assertion))
        .route("/v1/assertions/{id}", get(assertion))
        .route("/v1/monographs", post(create_monograph))
        .route("/v1/monographs/{id}", get(monograph))
        .route(
            "/v1/monographs/{book}/editions",
            get(editions).post(publish),
        )
        .route("/v1/monographs/{book}/editions/{edition}", get(edition))
        .route(
            "/v1/monographs/{book}/editions/{edition}/evidence",
            get(edition_evidence),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/atlas/{entity}",
            get(atlas_edges),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters",
            get(chapters),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}",
            get(passage),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}/notes",
            get(notes),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}/comparisons",
            get(passage_comparisons),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}/related",
            get(related_works),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/atlas",
            get(atlas_view),
        )
        .route("/v1/library", get(library))
        .route("/v1/comparisons", get(comparisons))
        .route("/v1/comparisons/{id}", get(comparison))
        .route("/v1/atlas/topics", get(atlas_topics))
        .route("/v1/atlas/topics/{id}", get(atlas_topic))
        .route("/v1/atlas/links", get(atlas_links))
        .route("/v1/atlas/{id}/neighbors", get(atlas_neighbors))
        .route("/v1/curators", get(curators))
        .route("/v1/drafts", get(drafts).post(save_draft))
        .route("/v1/drafts/publish", post(publish_draft))
        .route("/v1/drafts/{id}", get(draft).delete(delete_draft))
        .route("/v1/notes", post(save_note))
        .route("/v1/notes/{id}", axum::routing::delete(delete_note))
        .route("/v1/preferences", get(preferences).put(save_preferences))
        .route("/v1/bookmarks", get(bookmarks))
        .route(
            "/v1/bookmarks/{id}",
            put(add_bookmark).delete(remove_bookmark),
        )
        .route("/v1/imports", get(imports).post(save_import))
        .route("/v1/imports/legacy", post(import_legacy))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(middleware::from_fn(same_origin_guard))
        .with_state(service)
}

/// Strictly read-only JSON router for `--exposure public-internet`.
/// Omits all `POST`/`PUT`/`DELETE` mutation endpoints and private owner resources.
pub fn public_readonly_router(service: SharedService) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/v1/entities/{id}", get(entity))
        .route("/v1/evidence/{id}", get(evidence))
        .route("/v1/assertions/{id}", get(assertion))
        .route("/v1/monographs/{id}", get(monograph))
        .route("/v1/monographs/{book}/editions", get(editions))
        .route("/v1/monographs/{book}/editions/{edition}", get(edition))
        .route(
            "/v1/monographs/{book}/editions/{edition}/evidence",
            get(edition_evidence),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/atlas/{entity}",
            get(atlas_edges),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters",
            get(chapters),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}",
            get(passage),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}/comparisons",
            get(passage_comparisons),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/chapters/{chapter}/related",
            get(related_works),
        )
        .route(
            "/v1/monographs/{book}/editions/{edition}/atlas",
            get(atlas_view),
        )
        .route("/v1/library", get(library))
        .route("/v1/comparisons", get(comparisons))
        .route("/v1/comparisons/{id}", get(comparison))
        .route("/v1/atlas/topics", get(atlas_topics))
        .route("/v1/atlas/topics/{id}", get(atlas_topic))
        .route("/v1/atlas/links", get(atlas_links))
        .route("/v1/atlas/{id}/neighbors", get(atlas_neighbors))
        .route("/v1/curators", get(curators))
        .layer(middleware::from_fn(public_readonly_guard))
        .with_state(service)
}
async fn health(State(s): State<SharedService>) -> ApiResult<Json<serde_json::Value>> {
    s.health().await?;
    Ok(Json(json!({"status":"ok"})))
}
macro_rules! create {
    ($name:ident, $method:ident, $input:ty, $out:ty) => {
        async fn $name(
            State(s): State<SharedService>,
            Input(input): Input<$input>,
        ) -> ApiResult<(StatusCode, Json<$out>)> {
            Ok((StatusCode::CREATED, Json(s.$method(input).await?)))
        }
    };
}
macro_rules! read_id {
    ($name:ident, $method:ident, $out:ty) => {
        async fn $name(
            State(s): State<SharedService>,
            Path(id): Path<String>,
        ) -> ApiResult<Json<$out>> {
            Ok(Json(s.$method(id).await?))
        }
    };
}
create!(create_entity, create_entity, Entity, Entity);
create!(create_evidence, create_evidence, EvidenceInput, Evidence);
create!(create_assertion, create_assertion, Assertion, Assertion);
create!(
    create_monograph,
    create_monograph,
    MonographInput,
    Monograph
);
read_id!(entity, entity, Entity);
read_id!(evidence, evidence, Evidence);
read_id!(assertion, assertion, Assertion);
read_id!(monograph, monograph, Monograph);
read_id!(comparison, comparison, Comparison);
read_id!(draft, draft, Draft);
read_id!(atlas_topic, atlas_topic, AtlasNode);
async fn publish(
    State(s): State<SharedService>,
    Path(book): Path<String>,
    Input(input): Input<Publish>,
) -> ApiResult<(StatusCode, Json<Edition>)> {
    let result = s.publish(book, input).await?;
    Ok((
        if result.created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(result.edition),
    ))
}
async fn edition(
    State(s): State<SharedService>,
    Path((book, edition)): Path<(String, String)>,
) -> ApiResult<Json<Edition>> {
    Ok(Json(s.edition(book, edition).await?))
}
async fn atlas_edges(
    State(s): State<SharedService>,
    Path((book, edition, entity)): Path<(String, String, String)>,
    ApiQuery(q): ApiQuery<Page>,
) -> Response {
    let page = q;
    s.atlas_edges(book, edition, entity, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
async fn library(State(s): State<SharedService>, ApiQuery(q): ApiQuery<LibraryQuery>) -> Response {
    let page = ListRequest {
        after: q.after,
        limit: q.limit.unwrap_or(25),
    };
    let filter = LibraryFilter {
        query: q.query,
        curator_id: q.curator_id,
        subject_id: q.subject_id,
        kind: q.kind,
        bookmarked: q.bookmarked,
    };
    s.library(filter, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
macro_rules! list {
    ($name:ident, $method:ident) => {
        async fn $name(State(s): State<SharedService>, ApiQuery(q): ApiQuery<Listing>) -> Response {
            let page = q.request();
            s.$method(page)
                .await
                .map(Json)
                .map_err(ApiError)
                .into_response()
        }
    };
}
list!(comparisons, comparisons);
list!(atlas_topics, atlas_topics);
list!(curators, curators);
list!(drafts, drafts);
list!(bookmarks, bookmarks);
list!(imports, imports);
async fn chapters(
    State(s): State<SharedService>,
    Path((book, edition)): Path<(String, String)>,
    ApiQuery(q): ApiQuery<Listing>,
) -> Response {
    let page = q.request();
    let page = match page.after.map(|x| x.parse::<u32>()).transpose() {
        Ok(after) => ChapterRequest {
            after,
            limit: page.limit,
        },
        Err(_) => {
            return failure(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                "after must be an unsigned chapter ordinal",
            );
        }
    };
    s.chapters(book, edition, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
async fn passage(
    State(s): State<SharedService>,
    Path((monograph_id, edition_id, chapter)): Path<(String, String, u32)>,
) -> ApiResult<Json<Passage>> {
    Ok(Json(
        s.passage(PassageRef {
            monograph_id,
            edition_id,
            chapter,
        })
        .await?,
    ))
}
async fn atlas_neighbors(
    State(s): State<SharedService>,
    Path(id): Path<String>,
    ApiQuery(q): ApiQuery<Listing>,
) -> Response {
    let page = q.request();
    s.atlas_neighbors(id, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
macro_rules! save {
    ($name:ident, $method:ident, $ty:ty) => {
        async fn $name(
            State(s): State<SharedService>,
            Input(input): Input<$ty>,
        ) -> ApiResult<Json<$ty>> {
            Ok(Json(s.$method(input).await?))
        }
    };
}
save!(save_draft, save_draft, Draft);
save!(save_note, save_note, Note);
save!(save_preferences, save_preferences, Preferences);
save!(save_import, save_import, Import);
macro_rules! remove {
    ($name:ident, $method:ident) => {
        async fn $name(
            State(s): State<SharedService>,
            Path(id): Path<String>,
        ) -> ApiResult<StatusCode> {
            s.$method(id).await?;
            Ok(StatusCode::NO_CONTENT)
        }
    };
}
remove!(delete_draft, delete_draft);
remove!(delete_note, delete_note);
async fn preferences(State(s): State<SharedService>) -> ApiResult<Json<Preferences>> {
    Ok(Json(s.preferences().await?))
}
async fn add_bookmark(
    State(s): State<SharedService>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    s.set_bookmark(id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn remove_bookmark(
    State(s): State<SharedService>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    s.set_bookmark(id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn editions(
    State(s): State<SharedService>,
    Path(book): Path<String>,
    ApiQuery(q): ApiQuery<Listing>,
) -> Response {
    let page = q.request();
    s.editions(book, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
async fn atlas_view(
    State(s): State<SharedService>,
    Path((book, edition)): Path<(String, String)>,
    ApiQuery(q): ApiQuery<Page>,
) -> Response {
    let page = q;
    s.atlas_view(book, edition, page)
        .await
        .map(Json)
        .map_err(ApiError)
        .into_response()
}
macro_rules! passage_list {
    ($name:ident, $method:ident) => {
        async fn $name(
            State(s): State<SharedService>,
            Path((monograph_id, edition_id, chapter)): Path<(String, String, u32)>,
            ApiQuery(q): ApiQuery<Listing>,
        ) -> Response {
            let page = q.request();
            s.$method(
                PassageRef {
                    monograph_id,
                    edition_id,
                    chapter,
                },
                page,
            )
            .await
            .map(Json)
            .map_err(ApiError)
            .into_response()
        }
    };
}
passage_list!(notes, notes);
passage_list!(passage_comparisons, passage_comparisons);
passage_list!(related_works, related_works);
async fn publish_draft(
    State(s): State<SharedService>,
    Input(input): Input<DraftPublication>,
) -> ApiResult<(StatusCode, Json<Edition>)> {
    let result = s.publish_draft(input).await?;
    Ok((
        if result.created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(result.edition),
    ))
}
async fn import_legacy(
    State(s): State<SharedService>,
    Input(input): Input<LegacyImport>,
) -> ApiResult<Json<ImportReport>> {
    Ok(Json(s.import_legacy(input).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceQuery {
    after: Option<i64>,
    limit: Option<u16>,
}
async fn edition_evidence(
    State(s): State<SharedService>,
    Path((book, edition)): Path<(String, String)>,
    ApiQuery(q): ApiQuery<EvidenceQuery>,
) -> Response {
    s.edition_evidence(
        book,
        edition,
        EvidenceRequest {
            after: q.after,
            limit: q.limit.unwrap_or(25),
        },
    )
    .await
    .map(Json)
    .map_err(ApiError)
    .into_response()
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkQuery {
    after_source: Option<String>,
    after_target: Option<String>,
    limit: Option<u16>,
}
async fn atlas_links(State(s): State<SharedService>, ApiQuery(q): ApiQuery<LinkQuery>) -> Response {
    let after = match (q.after_source, q.after_target) {
        (None, None) => None,
        (Some(source), Some(target)) => Some(AtlasLinkCursor { source, target }),
        _ => {
            return failure(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                "both after_source and after_target are required",
            );
        }
    };
    s.atlas_links(AtlasLinkRequest {
        after,
        limit: q.limit.unwrap_or(25),
    })
    .await
    .map(Json)
    .map_err(ApiError)
    .into_response()
}
