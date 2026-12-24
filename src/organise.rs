use crate::library::{DocumentId, Folder, FolderProblem, Library, normalise_folder_path};
use crate::upload::{DocumentTitle, TitleProblem};

const TOP_LEVEL_PARENT: &str = "";
const TRASH_PARENT: &str = "trash";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    TopLevel,
    Folder(DocumentId),
    Trash,
}

impl Placement {
    pub fn parent_id(self) -> String {
        match self {
            Self::TopLevel => TOP_LEVEL_PARENT.to_owned(),
            Self::Folder(id) => id.to_string(),
            Self::Trash => TRASH_PARENT.to_owned(),
        }
    }

    fn from_parent(parent: Option<DocumentId>) -> Self {
        parent.map_or(Self::TopLevel, Self::Folder)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub id: DocumentId,
    pub name: String,
    pub placement: Placement,
    pub description: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct NewFolder {
    pub name: DocumentTitle,
    pub placement: Placement,
    pub path: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum OrganiseProblem {
    #[error("the library holds no document or folder {0}")]
    Missing(DocumentId),
    #[error(transparent)]
    Folder(#[from] FolderProblem),
    #[error("the name is not usable: {0}")]
    Name(#[from] TitleProblem),
    #[error("{folder:?} cannot move into itself or a folder inside it")]
    IntoItself { folder: String },
    #[error("a folder path cannot be empty")]
    EmptyPath,
    #[error("the folder {0:?} already exists")]
    AlreadyExists(String),
}

enum Item<'a> {
    Document {
        name: &'a str,
        folder: &'a str,
        parent: Option<DocumentId>,
    },
    Folder(&'a Folder),
}

impl Item<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Document { name, .. } => name,
            Self::Folder(folder) => &folder.name,
        }
    }

    fn parent(&self) -> Option<DocumentId> {
        match self {
            Self::Document { parent, .. } => *parent,
            Self::Folder(folder) => folder.parent,
        }
    }

    fn path(&self) -> String {
        match self {
            Self::Document {
                name, folder: "", ..
            } => (*name).to_owned(),
            Self::Document { name, folder, .. } => format!("{folder}/{name}"),
            Self::Folder(folder) => folder.path.clone(),
        }
    }
}

fn item(library: &Library, id: DocumentId) -> Result<Item<'_>, OrganiseProblem> {
    if let Some(document) = library.document(id) {
        return Ok(Item::Document {
            name: &document.name,
            folder: &document.folder,
            parent: document.parent,
        });
    }
    library
        .folders
        .iter()
        .find(|folder| folder.id == id)
        .map(Item::Folder)
        .ok_or(OrganiseProblem::Missing(id))
}

fn describe_folder(path: &str) -> String {
    if path.is_empty() {
        "the top level".to_owned()
    } else {
        format!("{path:?}")
    }
}

pub fn move_to_folder(
    library: &Library,
    id: DocumentId,
    folder_path: &str,
) -> Result<Change, OrganiseProblem> {
    let moving = item(library, id)?;
    let destination_path = normalise_folder_path(folder_path);
    let placement = Placement::from_parent(library.folder(&destination_path)?);
    if let Item::Folder(folder) = &moving {
        let inside = destination_path == folder.path
            || destination_path.starts_with(&format!("{}/", folder.path));
        if inside {
            return Err(OrganiseProblem::IntoItself {
                folder: folder.path.clone(),
            });
        }
    }
    Ok(Change {
        id,
        name: moving.name().to_owned(),
        placement,
        description: format!(
            "Moved {:?} to {}.",
            moving.path(),
            describe_folder(&destination_path)
        ),
    })
}

pub fn rename(library: &Library, id: DocumentId, name: String) -> Result<Change, OrganiseProblem> {
    let renaming = item(library, id)?;
    let name = DocumentTitle::try_from(name)?;
    Ok(Change {
        id,
        name: name.as_str().to_owned(),
        placement: Placement::from_parent(renaming.parent()),
        description: format!("Renamed {:?} to {:?}.", renaming.path(), name.as_str()),
    })
}

pub fn move_to_trash(library: &Library, id: DocumentId) -> Result<Change, OrganiseProblem> {
    let trashing = item(library, id)?;
    Ok(Change {
        id,
        name: trashing.name().to_owned(),
        placement: Placement::Trash,
        description: format!(
            "Moved {:?} to the tablet's trash, where it can be restored until the trash is emptied.",
            trashing.path()
        ),
    })
}

pub fn new_folder(library: &Library, path: &str) -> Result<NewFolder, OrganiseProblem> {
    let path = normalise_folder_path(path);
    let (parent_path, name) = match path.rsplit_once('/') {
        Some((parent_path, name)) => (parent_path, name),
        None if path.is_empty() => return Err(OrganiseProblem::EmptyPath),
        None => ("", path.as_str()),
    };
    if library.folders.iter().any(|folder| folder.path == path) {
        return Err(OrganiseProblem::AlreadyExists(path));
    }
    let placement = Placement::from_parent(library.folder(parent_path)?);
    Ok(NewFolder {
        name: DocumentTitle::try_from(name.to_owned())?,
        placement,
        path,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{OrganiseProblem, Placement, move_to_folder, move_to_trash, new_folder, rename};
    use crate::library::{DocumentId, FolderProblem, Library, RawTree};

    const WORK: &str = "11111111-1111-4111-8111-111111111111";
    const MEETINGS: &str = "22222222-2222-4222-8222-222222222222";
    const NOTES: &str = "33333333-3333-4333-8333-333333333333";
    const PAPER: &str = "44444444-4444-4444-8444-444444444444";

    fn id(text: &str) -> DocumentId {
        DocumentId::try_from(text.to_owned()).unwrap()
    }

    fn library() -> Library {
        let tree: RawTree = serde_json::from_value(json!({
            "Entries": [
                {
                    "id": WORK, "name": "Work", "isFolder": true,
                    "lastModified": "2026-12-01T09:00:00Z",
                    "children": [
                        {
                            "id": MEETINGS, "name": "Meetings", "isFolder": true,
                            "lastModified": "2026-12-01T09:00:00Z",
                            "children": [
                                { "id": NOTES, "name": "Notes", "type": "notebook", "size": 1,
                                  "lastModified": "2026-12-01T09:00:00Z" }
                            ]
                        }
                    ]
                },
                { "id": PAPER, "name": "Paper", "type": "pdf", "size": 1,
                  "lastModified": "2026-12-01T09:00:00Z" }
            ]
        }))
        .unwrap();
        Library::try_from(tree).unwrap()
    }

    #[test]
    fn a_document_moves_into_a_folder_keeping_its_name() {
        let change = move_to_folder(&library(), id(PAPER), "Work/Meetings").unwrap();

        assert_eq!(change.name, "Paper");
        assert_eq!(change.placement, Placement::Folder(id(MEETINGS)));
        assert_eq!(change.description, "Moved \"Paper\" to \"Work/Meetings\".");
    }

    #[test]
    fn an_empty_folder_path_moves_to_the_top_level() {
        let change = move_to_folder(&library(), id(NOTES), " ").unwrap();

        assert_eq!(change.placement, Placement::TopLevel);
        assert_eq!(change.placement.parent_id(), "");
    }

    #[test]
    fn a_folder_cannot_move_into_itself_or_beneath_itself() {
        let library = library();

        assert_eq!(
            move_to_folder(&library, id(WORK), "Work/Meetings"),
            Err(OrganiseProblem::IntoItself {
                folder: "Work".to_owned()
            })
        );
        assert_eq!(
            move_to_folder(&library, id(WORK), "Work"),
            Err(OrganiseProblem::IntoItself {
                folder: "Work".to_owned()
            })
        );
    }

    #[test]
    fn a_move_to_a_missing_folder_is_refused_by_name() {
        assert_eq!(
            move_to_folder(&library(), id(PAPER), "Home"),
            Err(OrganiseProblem::Folder(FolderProblem::Missing(
                "Home".to_owned()
            )))
        );
    }

    #[test]
    fn renaming_keeps_the_entry_where_it_is() {
        let change = rename(&library(), id(MEETINGS), "  Minutes ".to_owned()).unwrap();

        assert_eq!(change.name, "Minutes");
        assert_eq!(change.placement, Placement::Folder(id(WORK)));
    }

    #[test]
    fn a_name_with_a_slash_is_refused() {
        rename(&library(), id(PAPER), "a/b".to_owned()).unwrap_err();
    }

    #[test]
    fn trashing_moves_to_the_trash_parent() {
        let change = move_to_trash(&library(), id(NOTES)).unwrap();

        assert_eq!(change.placement.parent_id(), "trash");
        assert_eq!(change.name, "Notes");
    }

    #[test]
    fn an_unknown_id_is_refused() {
        let unknown = id("55555555-5555-4555-8555-555555555555");

        assert_eq!(
            move_to_trash(&library(), unknown),
            Err(OrganiseProblem::Missing(unknown))
        );
    }

    #[test]
    fn a_new_folder_goes_under_an_existing_parent() {
        let folder = new_folder(&library(), "Work/Reading").unwrap();

        assert_eq!(folder.name.as_str(), "Reading");
        assert_eq!(folder.placement, Placement::Folder(id(WORK)));
        assert_eq!(
            new_folder(&library(), "Studio").unwrap().placement,
            Placement::TopLevel
        );
    }

    #[test]
    fn a_new_folder_needs_its_parent_and_a_free_path() {
        let library = library();

        assert_eq!(
            new_folder(&library, "Work/Meetings"),
            Err(OrganiseProblem::AlreadyExists("Work/Meetings".to_owned()))
        );
        assert_eq!(
            new_folder(&library, "Home/Reading"),
            Err(OrganiseProblem::Folder(FolderProblem::Missing(
                "Home".to_owned()
            )))
        );
        assert_eq!(new_folder(&library, "/"), Err(OrganiseProblem::EmptyPath));
    }
}
