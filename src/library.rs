use std::fmt;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const FOLDER_SEPARATOR: char = '/';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DocumentId(Uuid);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "{text:?} is not a reMarkable document id, which is a UUID such as 0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0"
)]
pub struct DocumentIdProblem {
    text: String,
}

impl TryFrom<String> for DocumentId {
    type Error = DocumentIdProblem;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Uuid::try_parse(text.trim())
            .map(Self)
            .map_err(|_not_a_uuid| DocumentIdProblem { text })
    }
}

impl From<DocumentId> for String {
    fn from(id: DocumentId) -> Self {
        id.to_string()
    }
}

impl fmt::Display for DocumentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(formatter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentKind {
    Notebook,
    Pdf,
    Epub,
}

impl DocumentKind {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "notebook" => Some(Self::Notebook),
            "pdf" => Some(Self::Pdf),
            "epub" => Some(Self::Epub),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Document {
    pub id: DocumentId,
    pub name: String,
    pub folder: String,
    #[serde(skip)]
    pub parent: Option<DocumentId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<DocumentKind>,
    pub last_modified: DateTime<FixedOffset>,
    pub size_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct Folder {
    pub id: DocumentId,
    pub path: String,
    #[serde(skip)]
    pub name: String,
    #[serde(skip)]
    pub parent: Option<DocumentId>,
}

#[derive(Debug, Default)]
pub struct Library {
    pub documents: Vec<Document>,
    pub folders: Vec<Folder>,
}

#[derive(Debug, Deserialize)]
pub struct RawTree {
    #[serde(rename = "Entries")]
    entries: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEntry {
    id: String,
    name: String,
    last_modified: DateTime<FixedOffset>,
    #[serde(default)]
    is_folder: bool,
    #[serde(default)]
    children: Vec<RawEntry>,
    #[serde(rename = "type")]
    document_type: Option<String>,
    size: Option<i64>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the library holds entries that cannot be read: {}", .0.join("; "))]
pub struct LibraryProblem(Vec<String>);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum FolderProblem {
    #[error("there is no folder {0:?}")]
    Missing(String),
    #[error("{count} folders are called {path:?}, so the path does not say which one")]
    Ambiguous { path: String, count: usize },
}

impl TryFrom<RawTree> for Library {
    type Error = LibraryProblem;

    fn try_from(tree: RawTree) -> Result<Self, Self::Error> {
        let mut library = Self::default();
        let mut problems = Vec::new();
        for entry in tree.entries {
            library.add(entry, "", None, &mut problems);
        }
        if problems.is_empty() {
            Ok(library)
        } else {
            Err(LibraryProblem(problems))
        }
    }
}

impl Library {
    fn add(
        &mut self,
        entry: RawEntry,
        parent_path: &str,
        parent: Option<DocumentId>,
        problems: &mut Vec<String>,
    ) {
        let path = if parent_path.is_empty() {
            entry.name.clone()
        } else {
            format!("{parent_path}{FOLDER_SEPARATOR}{}", entry.name)
        };
        let id = match DocumentId::try_from(entry.id) {
            Ok(id) => id,
            Err(problem) => {
                problems.push(format!("{path:?}: {problem}"));
                return;
            }
        };
        if entry.is_folder {
            for child in entry.children {
                self.add(child, &path, Some(id), problems);
            }
            self.folders.push(Folder {
                id,
                path,
                name: entry.name,
                parent,
            });
            return;
        }
        let kind = entry.document_type.as_deref().and_then(DocumentKind::parse);
        match entry.size.and_then(|size| u64::try_from(size).ok()) {
            Some(size_bytes) => self.documents.push(Document {
                id,
                name: entry.name,
                folder: parent_path.to_owned(),
                parent,
                kind,
                last_modified: entry.last_modified,
                size_bytes,
            }),
            None => problems.push(format!("{path:?} has size {:?}", entry.size)),
        }
    }

    pub fn document(&self, id: DocumentId) -> Option<&Document> {
        self.documents.iter().find(|document| document.id == id)
    }

    pub fn folder(&self, path: &str) -> Result<Option<DocumentId>, FolderProblem> {
        let wanted = normalise_folder_path(path);
        if wanted.is_empty() {
            return Ok(None);
        }
        let matches: Vec<DocumentId> = self
            .folders
            .iter()
            .filter(|folder| folder.path == wanted)
            .map(|folder| folder.id)
            .collect();
        match matches.as_slice() {
            [] => Err(FolderProblem::Missing(wanted)),
            [only] => Ok(Some(*only)),
            several => Err(FolderProblem::Ambiguous {
                path: wanted,
                count: several.len(),
            }),
        }
    }
}

pub fn normalise_folder_path(path: &str) -> String {
    path.split(FOLDER_SEPARATOR)
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::{DocumentId, DocumentKind, FolderProblem, Library, RawTree};

    proptest! {
        #[test]
        fn every_uuid_is_a_document_id_that_survives_serializing(bytes in any::<[u8; 16]>()) {
            let text = uuid::Uuid::from_bytes(bytes).hyphenated().to_string();
            let id = DocumentId::try_from(text.clone()).unwrap();
            prop_assert_eq!(String::from(id), text.clone());
            let json = serde_json::to_string(&id).unwrap();
            prop_assert_eq!(serde_json::from_str::<DocumentId>(&json).unwrap(), id);
        }

        #[test]
        fn text_that_is_not_a_uuid_is_refused(text in "[g-z ]{0,40}") {
            prop_assert!(DocumentId::try_from(text).is_err());
        }
    }

    fn tree() -> RawTree {
        serde_json::from_value(json!({
            "Entries": [
                {
                    "id": "11111111-1111-4111-8111-111111111111",
                    "name": "Work",
                    "isFolder": true,
                    "lastModified": "2026-12-01T09:00:00Z",
                    "children": [
                        {
                            "id": "22222222-2222-4222-8222-222222222222",
                            "name": "Meetings",
                            "type": "notebook",
                            "size": 2048,
                            "lastModified": "2026-12-02T10:30:00.123+01:00"
                        }
                    ]
                },
                {
                    "id": "33333333-3333-4333-8333-333333333333",
                    "name": "Paper",
                    "type": "pdf",
                    "size": 1,
                    "lastModified": "0001-01-01T00:00:00Z"
                }
            ],
            "Trash": []
        }))
        .unwrap()
    }

    #[test]
    fn documents_carry_the_path_of_their_folder() {
        let library = Library::try_from(tree()).unwrap();

        let folders: Vec<(&str, Option<DocumentKind>)> = library
            .documents
            .iter()
            .map(|document| (document.folder.as_str(), document.kind))
            .collect();
        assert_eq!(
            folders,
            [
                ("Work", Some(DocumentKind::Notebook)),
                ("", Some(DocumentKind::Pdf))
            ]
        );
    }

    #[test]
    fn a_folder_is_found_by_its_path_and_a_missing_one_is_named() {
        let library = Library::try_from(tree()).unwrap();

        assert_eq!(
            library.folder(" Work/ ").unwrap().map(|id| id.to_string()),
            Some("11111111-1111-4111-8111-111111111111".to_owned())
        );
        assert_eq!(library.folder("").unwrap(), None);
        assert_eq!(
            library.folder("Home"),
            Err(FolderProblem::Missing("Home".to_owned()))
        );
    }

    #[test]
    fn a_web_upload_whose_type_rmfakecloud_reports_as_its_name_is_listed_without_a_kind() {
        let tree: RawTree = serde_json::from_value(json!({
            "Entries": [{
                "id": "44444444-4444-4444-8444-444444444444",
                "name": "Weekly Plan",
                "type": "Weekly Plan",
                "size": 1,
                "lastModified": "2026-12-01T09:00:00Z"
            }]
        }))
        .unwrap();

        let library = Library::try_from(tree).unwrap();

        assert_eq!(library.documents.first().unwrap().kind, None);
    }

    #[test]
    fn a_document_with_a_negative_size_fails_the_whole_listing_by_name() {
        let tree: RawTree = serde_json::from_value(json!({
            "Entries": [{
                "id": "44444444-4444-4444-8444-444444444444",
                "name": "Odd",
                "type": "pdf",
                "size": -1,
                "lastModified": "2026-12-01T09:00:00Z"
            }]
        }))
        .unwrap();

        let problem = Library::try_from(tree).unwrap_err().to_string();
        assert!(problem.contains("\"Odd\""), "{problem}");
    }
}
