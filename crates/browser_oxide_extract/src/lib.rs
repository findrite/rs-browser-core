//! Content extraction over a [`DomSnapshot`].
//!
//! Every extractor reads the snapshot only, so it works the same on a
//! document from any backend. Every item it returns carries a [`Loc`]: the
//! stable id and source path of the node it came from.
//!
//! Extracted content is data, never markup: text has control characters
//! removed, URLs are classified by scheme and only `http`/`https` ones are
//! resolved, and the values of password and hidden form fields are left out.

mod forms;
mod headings;
mod jsonld;
mod links;
mod lists;
mod main_content;
mod media;
mod metadata;
mod tables;
mod text;
mod util;

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

pub use forms::{extract_forms, Control, Form, LabelSource, SelectOption};
pub use headings::{extract_headings, Heading, HeadingSource};
pub use jsonld::{extract_json_ld, JsonLdBlock, MAX_JSON_LD_BYTES};
pub use links::{extract_links, Link, LinkKind, LinkTextSource};
pub use lists::{extract_lists, ItemRole, List, ListItem, ListKind, MAX_LIST_DEPTH};
pub use main_content::{extract_main_content, MainContent, MainMethod};
pub use media::{
    extract_media, AltState, AvItem, AvKind, Frame, FrameKind, Image, InlineSvg, Media,
    MediaSource, SrcsetCandidate, Track,
};
pub use metadata::{extract_metadata, LinkTag, MetaKind, MetaTag, Metadata, Pair};
pub use tables::{extract_tables, Cell, Table, TablePurpose, MAX_GRID_CELLS};
pub use text::{inline_text, is_hidden, visible_text};
pub use util::{document_base, Loc, UrlRef};

/// Everything the extractors find in one document.
#[derive(Debug, Clone, Serialize)]
pub struct Extraction {
    pub metadata: Metadata,
    pub json_ld: Vec<JsonLdBlock>,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub media: Media,
    pub tables: Vec<Table>,
    pub lists: Vec<List>,
    pub forms: Vec<Form>,
    pub main_content: MainContent,
}

/// Run every extractor.
pub fn extract_all(snapshot: &DomSnapshot) -> Extraction {
    Extraction {
        metadata: extract_metadata(snapshot),
        json_ld: extract_json_ld(snapshot),
        headings: extract_headings(snapshot),
        links: extract_links(snapshot),
        media: extract_media(snapshot),
        tables: extract_tables(snapshot),
        lists: extract_lists(snapshot),
        forms: extract_forms(snapshot),
        main_content: extract_main_content(snapshot),
    }
}
