use std::fmt;

const MAXIMUM_TITLE_CHARACTERS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadKind {
    Pdf,
    Epub,
}

impl UploadKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Epub => "epub",
        }
    }

    fn signature(self) -> &'static [u8] {
        match self {
            Self::Pdf => b"%PDF-",
            Self::Epub => b"PK\x03\x04",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentTitle(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TitleProblem {
    #[error("a document title cannot be empty")]
    Empty,
    #[error("a document title cannot contain '/' or control characters")]
    ForbiddenCharacter,
    #[error("a document title is at most {MAXIMUM_TITLE_CHARACTERS} characters")]
    TooLong,
}

impl TryFrom<String> for DocumentTitle {
    type Error = TitleProblem;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let title = text.trim();
        if title.is_empty() {
            return Err(TitleProblem::Empty);
        }
        if title
            .chars()
            .any(|character| character == '/' || character.is_control())
        {
            return Err(TitleProblem::ForbiddenCharacter);
        }
        if title.chars().count() > MAXIMUM_TITLE_CHARACTERS {
            return Err(TitleProblem::TooLong);
        }
        Ok(Self(title.to_owned()))
    }
}

impl DocumentTitle {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DocumentTitle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadFileName {
    title: DocumentTitle,
    kind: UploadKind,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum FileNameProblem {
    #[error("{0:?} does not end in .pdf or .epub, the only files the tablet accepts")]
    UnsupportedExtension(String),
    #[error("the name before the extension is not usable: {0}")]
    Title(#[from] TitleProblem),
}

impl TryFrom<String> for UploadFileName {
    type Error = FileNameProblem;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let trimmed = text.trim();
        let (stem, extension) = trimmed
            .rsplit_once('.')
            .ok_or_else(|| FileNameProblem::UnsupportedExtension(text.clone()))?;
        let kind = match extension.to_ascii_lowercase().as_str() {
            "pdf" => UploadKind::Pdf,
            "epub" => UploadKind::Epub,
            _ => return Err(FileNameProblem::UnsupportedExtension(text)),
        };
        let title = DocumentTitle::try_from(stem.to_owned())?;
        Ok(Self { title, kind })
    }
}

impl UploadFileName {
    pub fn for_epub(title: DocumentTitle) -> Self {
        Self {
            title,
            kind: UploadKind::Epub,
        }
    }
}

impl fmt::Display for UploadFileName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}", self.title, self.kind.extension())
    }
}

#[derive(Debug)]
pub struct UploadFile {
    pub name: UploadFileName,
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the content of {name} does not start like a {kind:?} file")]
pub struct ContentProblem {
    name: String,
    kind: UploadKind,
}

impl UploadFile {
    pub fn new(name: UploadFileName, bytes: Vec<u8>) -> Result<Self, ContentProblem> {
        if bytes.starts_with(name.kind.signature()) {
            Ok(Self { name, bytes })
        } else {
            Err(ContentProblem {
                name: name.to_string(),
                kind: name.kind,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{DocumentTitle, FileNameProblem, TitleProblem, UploadFile, UploadFileName};

    proptest! {
        #[test]
        fn a_plain_title_survives_as_a_file_name(title in "[A-Za-z0-9][A-Za-z0-9 ._-]{0,60}[A-Za-z0-9]", upper in any::<bool>()) {
            let extension = if upper { "PDF" } else { "pdf" };
            let name = UploadFileName::try_from(format!("{title}.{extension}")).unwrap();
            prop_assert_eq!(name.to_string(), format!("{title}.pdf"));
            prop_assert_eq!(UploadFileName::try_from(name.to_string()).unwrap(), name);
        }

        #[test]
        fn a_title_with_a_slash_is_refused(left in "[a-z]{1,10}", right in "[a-z]{1,10}") {
            let title = format!("{left}/{right}");
            prop_assert!(DocumentTitle::try_from(title).is_err());
        }

        #[test]
        fn other_extensions_are_refused(stem in "[a-z]{1,10}", extension in "(txt|docx|rm|png)") {
            let refused = matches!(
                UploadFileName::try_from(format!("{stem}.{extension}")),
                Err(FileNameProblem::UnsupportedExtension(_))
            );
            prop_assert!(refused);
        }
    }

    #[test]
    fn an_empty_title_is_refused() {
        assert_eq!(
            DocumentTitle::try_from("   ".to_owned()),
            Err(TitleProblem::Empty)
        );
        assert_eq!(
            UploadFileName::try_from(".pdf".to_owned()),
            Err(FileNameProblem::Title(TitleProblem::Empty))
        );
    }

    #[test]
    fn content_must_match_its_extension() {
        let name = UploadFileName::try_from("Paper.pdf".to_owned()).unwrap();

        UploadFile::new(name.clone(), b"%PDF-1.7".to_vec()).unwrap();
        UploadFile::new(name, b"PK\x03\x04".to_vec()).unwrap_err();
    }
}
