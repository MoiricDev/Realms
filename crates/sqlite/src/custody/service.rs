#![forbid(unsafe_code)]
//! `realms_app::Service` implementation for `CustodyStore`.

use super::{CustodyStore, merge_lists, require_public};
use realms_app::{BoxFuture, Service};
use realms_core::*;

macro_rules! read_vis_fallback {
    ($f:ident ($($a:ident : $t:ty),*) -> $r:ty, key = $k:expr) => {
        fn $f(&self, $($a : $t),*) -> BoxFuture<'_, $r> {
            Box::pin(async move {
                match self {
                    Self::PublicInternet { public } => {
                        let res = public.$f($($a.clone()),*).await?;
                        require_public(res.visibility, &$k)?;
                        Ok(res)
                    }
                    Self::Sovereign { private, public } => match private.$f($($a.clone()),*).await {
                        Ok(v) => Ok(v),
                        Err(realms_app::Error::Missing(_)) => public.$f($($a),*).await,
                        Err(e) => Err(e),
                    },
                }
            })
        }
    };
}

macro_rules! read_edition_guarded {
    ($f:ident ($book:ident : String, $ed:ident : String $(, $a:ident : $t:ty)*) -> $r:ty) => {
        fn $f(&self, $book: String, $ed: String $(, $a: $t)*) -> BoxFuture<'_, $r> {
            Box::pin(async move {
                match self {
                    Self::PublicInternet { public } => {
                        let m = public.monograph($book.clone()).await?;
                        require_public(m.visibility, &$book)?;
                        let e = public.edition($book.clone(), $ed.clone()).await?;
                        require_public(e.visibility, &$ed)?;
                        public.$f($book, $ed $(, $a)*).await
                    }
                    Self::Sovereign { private, public } => {
                        match private.$f($book.clone(), $ed.clone() $(, $a.clone())*).await {
                            Ok(v) => Ok(v),
                            Err(realms_app::Error::Missing(_)) => public.$f($book, $ed $(, $a)*).await,
                            Err(e) => Err(e),
                        }
                    }
                }
            })
        }
    };
}

macro_rules! write_vis {
    ($f:ident ($i:ident : $t:ty) -> $r:ty) => {
        fn $f(&self, $i: $t) -> BoxFuture<'_, $r> {
            Box::pin(async move { self.write_target($i.visibility)?.$f($i).await })
        }
    };
}

macro_rules! private_only {
    ($f:ident ($($a:ident : $t:ty),*) -> $r:ty) => {
        fn $f(&self, $($a : $t),*) -> BoxFuture<'_, $r> {
            Box::pin(async move { self.private_write()?.$f($($a),*).await })
        }
    };
}

macro_rules! pub_only {
    ($f:ident ($($a:ident : $t:ty),*) -> $r:ty) => {
        fn $f(&self, $($a : $t),*) -> BoxFuture<'_, $r> {
            Box::pin(async move { self.public_db().$f($($a),*).await })
        }
    };
}

impl Service for CustodyStore {
    fn health(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.public_db().health().await?;
            if let Some(p) = self.private_db() {
                p.health().await?;
            }
            Ok(())
        })
    }
    write_vis!(create_entity(input: Entity) -> Entity);
    write_vis!(create_evidence(input: EvidenceInput) -> Evidence);
    write_vis!(create_assertion(input: Assertion) -> Assertion);
    write_vis!(create_monograph(input: MonographInput) -> Monograph);
    fn publish(&self, book: String, input: Publish) -> BoxFuture<'_, realms_app::Published> {
        Box::pin(async move {
            self.write_target(input.visibility)?
                .publish(book, input)
                .await
        })
    }

    read_vis_fallback!(entity(id: String) -> Entity, key = id);
    read_vis_fallback!(evidence(id: String) -> Evidence, key = id);
    read_vis_fallback!(assertion(id: String) -> Assertion, key = id);
    read_vis_fallback!(monograph(id: String) -> Monograph, key = id);
    read_vis_fallback!(
        edition(book: String, edition: String) -> Edition,
        key = edition
    );

    read_edition_guarded!(
        edition_evidence(book: String, edition: String, page: EvidenceRequest) -> EvidencePage
    );
    read_edition_guarded!(
        atlas_edges(book: String, edition: String, entity: String, page: Page) -> EdgePage
    );
    read_edition_guarded!(
        chapters(book: String, edition: String, page: ChapterRequest) -> ChapterPage
    );
    read_edition_guarded!(atlas_view(book: String, edition: String, page: Page) -> EditionAtlas);

    fn passage(&self, reference: PassageRef) -> BoxFuture<'_, Passage> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => {
                    let m = public.monograph(reference.monograph_id.clone()).await?;
                    require_public(m.visibility, &reference.monograph_id)?;
                    let e = public
                        .edition(reference.monograph_id.clone(), reference.edition_id.clone())
                        .await?;
                    require_public(e.visibility, &reference.edition_id)?;
                    public.passage(reference).await
                }
                Self::Sovereign { private, public } => {
                    match private.passage(reference.clone()).await {
                        Ok(v) => Ok(v),
                        Err(realms_app::Error::Missing(_)) => public.passage(reference).await,
                        Err(e) => Err(e),
                    }
                }
            }
        })
    }
    fn atlas_topic(&self, id: String) -> BoxFuture<'_, AtlasNode> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => public.atlas_topic(id).await,
                Self::Sovereign { private, public } => {
                    match private.atlas_topic(id.clone()).await {
                        Ok(v) => Ok(v),
                        Err(realms_app::Error::Missing(_)) => public.atlas_topic(id).await,
                        Err(e) => Err(e),
                    }
                }
            }
        })
    }
    fn library(
        &self,
        filter: LibraryFilter,
        page: ListRequest,
    ) -> BoxFuture<'_, List<LibraryItem>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => {
                    let mut list = public.library(filter, page).await?;
                    list.items.retain(|i| i.visibility == Visibility::Public);
                    Ok(list)
                }
                Self::Sovereign { private, public } => Ok(merge_lists(
                    private.library(filter.clone(), page.clone()).await?,
                    public.library(filter, page.clone()).await?,
                    |x| &x.id,
                    &page,
                )),
            }
        })
    }
    fn editions(&self, book: String, page: ListRequest) -> BoxFuture<'_, List<Edition>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => {
                    let m = public.monograph(book.clone()).await?;
                    require_public(m.visibility, &book)?;
                    let mut list = public.editions(book, page).await?;
                    list.items.retain(|e| e.visibility == Visibility::Public);
                    Ok(list)
                }
                Self::Sovereign { private, public } => {
                    match private.editions(book.clone(), page.clone()).await {
                        Ok(l) => Ok(l),
                        Err(realms_app::Error::Missing(_)) => public.editions(book, page).await,
                        Err(e) => Err(e),
                    }
                }
            }
        })
    }

    pub_only!(comparison(id: String) -> Comparison);
    pub_only!(passage_comparisons(r: PassageRef, p: ListRequest) -> List<Comparison>);
    pub_only!(related_works(r: PassageRef, p: ListRequest) -> List<LibraryItem>);
    pub_only!(comparisons(page: ListRequest) -> List<Comparison>);
    pub_only!(atlas_links(page: AtlasLinkRequest) -> AtlasLinkPage);
    pub_only!(atlas_neighbors(id: String, page: ListRequest) -> List<AtlasNode>);

    fn atlas_topics(&self, page: ListRequest) -> BoxFuture<'_, List<AtlasNode>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => public.atlas_topics(page).await,
                Self::Sovereign { private, public } => Ok(merge_lists(
                    private.atlas_topics(page.clone()).await?,
                    public.atlas_topics(page.clone()).await?,
                    |x| &x.id,
                    &page,
                )),
            }
        })
    }
    fn curators(&self, page: ListRequest) -> BoxFuture<'_, List<Curator>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { public } => public.curators(page).await,
                Self::Sovereign { private, public } => Ok(merge_lists(
                    private.curators(page.clone()).await?,
                    public.curators(page.clone()).await?,
                    |x| &x.id,
                    &page,
                )),
            }
        })
    }
    fn notes(&self, r: PassageRef, p: ListRequest) -> BoxFuture<'_, List<Note>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { .. } => Ok(List {
                    items: vec![],
                    next_after: None,
                }),
                Self::Sovereign { private, .. } => private.notes(r, p).await,
            }
        })
    }
    fn preferences(&self) -> BoxFuture<'_, Preferences> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { .. } => Ok(Preferences {
                    theme: Theme::Editorial,
                    current_passage: None,
                }),
                Self::Sovereign { private, .. } => private.preferences().await,
            }
        })
    }
    fn bookmarks(&self, p: ListRequest) -> BoxFuture<'_, List<String>> {
        Box::pin(async move {
            match self {
                Self::PublicInternet { .. } => Ok(List {
                    items: vec![],
                    next_after: None,
                }),
                Self::Sovereign { private, .. } => private.bookmarks(p).await,
            }
        })
    }

    private_only!(draft(id: String) -> Draft);
    private_only!(drafts(page: ListRequest) -> List<Draft>);
    private_only!(save_draft(draft: Draft) -> Draft);
    private_only!(publish_draft(input: DraftPublication) -> realms_app::Published);
    private_only!(delete_draft(id: String) -> ());
    private_only!(save_note(note: Note) -> Note);
    private_only!(delete_note(id: String) -> ());
    private_only!(save_preferences(prefs: Preferences) -> Preferences);
    private_only!(set_bookmark(book: String, saved: bool) -> ());
    private_only!(imports(page: ListRequest) -> List<Import>);
    private_only!(save_import(import: Import) -> Import);
    private_only!(import_legacy(input: LegacyImport) -> ImportReport);
}
