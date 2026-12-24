use std::collections::HashMap;
use std::io::{Cursor, Read};

use serde::Deserialize;

use crate::library::DocumentKind;

const CONTENT_SUFFIX: &str = ".content";
const LINES_SUFFIX: &str = ".rm";
const PDF_SUFFIX: &str = ".pdf";
const INSERTED_PAGE: i64 = -1;

#[derive(Debug)]
pub struct DocumentArchive {
    pub kind: DocumentKind,
    pub pages: Vec<ArchivePage>,
    pub pdf: Option<Vec<u8>>,
}

enum EntryRole {
    Content,
    Pdf,
    Lines(String),
}

impl EntryRole {
    fn of(name: &str) -> Option<Self> {
        match name.rsplit_once('/') {
            Some((_, file)) => file
                .strip_suffix(LINES_SUFFIX)
                .map(|page_id| Self::Lines(page_id.to_owned())),
            None if name.ends_with(CONTENT_SUFFIX) => Some(Self::Content),
            None if name.ends_with(PDF_SUFFIX) => Some(Self::Pdf),
            None => None,
        }
    }
}

#[derive(Debug)]
pub struct ArchivePage {
    pub source_page: Option<u32>,
    pub lines: Option<Vec<u8>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveProblem {
    #[error("the document archive cannot be opened: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("reading {name} from the document archive failed: {error}")]
    Entry { name: String, error: std::io::Error },
    #[error("the document archive holds no .content file")]
    MissingContent,
    #[error("the document's .content file cannot be read: {0}")]
    Content(#[from] serde_json::Error),
    #[error("the document's .content file lists no pages in either known layout")]
    NoPageList,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContentFile {
    file_type: DocumentKind,
    #[serde(rename = "cPages")]
    page_catalogue: Option<PageCatalogue>,
    pages: Option<Vec<String>>,
    redirection_page_map: Option<Vec<i64>>,
}

#[derive(Deserialize)]
struct PageCatalogue {
    pages: Vec<CataloguePage>,
}

#[derive(Deserialize)]
struct CataloguePage {
    id: String,
    idx: Stamped<String>,
    deleted: Option<Stamped<u32>>,
    redir: Option<Stamped<u32>>,
}

#[derive(Deserialize)]
struct Stamped<T> {
    value: T,
}

struct PageReference {
    id: String,
    source_page: Option<u32>,
}

impl DocumentArchive {
    pub fn parse(bytes: Vec<u8>) -> Result<Self, ArchiveProblem> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let mut content: Option<Vec<u8>> = None;
        let mut pdf: Option<Vec<u8>> = None;
        let mut lines_by_page: HashMap<String, Vec<u8>> = HashMap::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            let name = entry.name().to_owned();
            let Some(role) = EntryRole::of(&name) else {
                continue;
            };
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|error| ArchiveProblem::Entry {
                    name: name.clone(),
                    error,
                })?;
            match role {
                EntryRole::Content => content = Some(data),
                EntryRole::Pdf => pdf = Some(data),
                EntryRole::Lines(page_id) => {
                    lines_by_page.insert(page_id, data);
                }
            }
        }
        let content: ContentFile =
            serde_json::from_slice(&content.ok_or(ArchiveProblem::MissingContent)?)?;
        let pages = page_references(
            content.page_catalogue,
            content.pages,
            content.redirection_page_map,
        )?
        .into_iter()
        .map(|reference| ArchivePage {
            source_page: reference.source_page,
            lines: lines_by_page.remove(&reference.id),
        })
        .collect();
        Ok(Self {
            kind: content.file_type,
            pages,
            pdf,
        })
    }
}

fn page_references(
    catalogue: Option<PageCatalogue>,
    page_ids: Option<Vec<String>>,
    redirection: Option<Vec<i64>>,
) -> Result<Vec<PageReference>, ArchiveProblem> {
    if let Some(catalogue) = catalogue {
        let mut pages: Vec<CataloguePage> = catalogue
            .pages
            .into_iter()
            .filter(|page| {
                page.deleted
                    .as_ref()
                    .is_none_or(|deleted| deleted.value == 0)
            })
            .collect();
        pages.sort_by(|left, right| left.idx.value.cmp(&right.idx.value));
        return Ok(pages
            .into_iter()
            .map(|page| PageReference {
                id: page.id,
                source_page: page.redir.map(|redirect| redirect.value),
            })
            .collect());
    }
    let page_ids = page_ids.ok_or(ArchiveProblem::NoPageList)?;
    let redirection = redirection.unwrap_or_default();
    Ok(page_ids
        .into_iter()
        .enumerate()
        .map(|(index, id)| PageReference {
            id,
            source_page: redirection
                .get(index)
                .filter(|source| **source != INSERTED_PAGE)
                .and_then(|source| u32::try_from(*source).ok()),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use serde_json::json;
    use zip::write::SimpleFileOptions;

    use super::{ArchiveProblem, DocumentArchive};
    use crate::library::DocumentKind;

    fn archive(content: &serde_json::Value, pages: &[&str]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("doc.content", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.to_string().as_bytes()).unwrap();
        for page in pages {
            writer
                .start_file(format!("doc/{page}.rm"), SimpleFileOptions::default())
                .unwrap();
            writer.write_all(page.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn catalogue_pages_are_ordered_by_index_and_deleted_ones_dropped() {
        let content = json!({
            "fileType": "pdf",
            "cPages": { "pages": [
                { "id": "second", "idx": { "timestamp": "1:2", "value": "bb" }, "redir": { "timestamp": "1:1", "value": 4 } },
                { "id": "gone", "idx": { "timestamp": "1:2", "value": "ba" }, "deleted": { "timestamp": "1:3", "value": 1 } },
                { "id": "first", "idx": { "timestamp": "1:2", "value": "aa" } }
            ]}
        });

        let parsed = DocumentArchive::parse(archive(&content, &["second", "gone"])).unwrap();

        assert_eq!(parsed.kind, DocumentKind::Pdf);
        let pages: Vec<(Option<u32>, Option<Vec<u8>>)> = parsed
            .pages
            .into_iter()
            .map(|page| (page.source_page, page.lines))
            .collect();
        assert_eq!(pages, [(None, None), (Some(4), Some(b"second".to_vec()))]);
    }

    #[test]
    fn the_older_page_list_is_read_with_its_redirection_map() {
        let content = json!({
            "fileType": "notebook",
            "pages": ["one", "two"],
            "redirectionPageMap": [-1, 0]
        });

        let parsed = DocumentArchive::parse(archive(&content, &["one"])).unwrap();

        let sources: Vec<Option<u32>> = parsed.pages.iter().map(|page| page.source_page).collect();
        assert_eq!(sources, [None, Some(0)]);
        assert!(parsed.pages.first().unwrap().lines.is_some());
    }

    #[test]
    fn an_archive_without_content_is_refused() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("other.txt", SimpleFileOptions::default())
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();

        assert!(matches!(
            DocumentArchive::parse(bytes),
            Err(ArchiveProblem::MissingContent)
        ));
    }
}
