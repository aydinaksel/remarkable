use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, Url};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::library::{DocumentId, Library, LibraryProblem, RawTree};
use crate::organise::{Change, NewFolder};
use crate::upload::UploadFile;

const LOGIN_PATH: &str = "ui/api/login";
const DOCUMENTS_PATH: &str = "ui/api/documents";
const UPLOAD_PATH: &str = "ui/api/documents/upload";
const FOLDERS_PATH: &str = "ui/api/folders";
const SYNC_PATH: &str = "ui/api/sync";
const ROOT_FOLDER: &str = "root";
const RMDOC_EXPORT: (&str, &str) = ("type", "rmdoc");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub base_url: String,
}

pub struct Account {
    pub username: String,
    pub password: SecretString,
}

pub struct Rmfakecloud {
    client: Client,
    base_url: Url,
    account: Account,
    session_token: Mutex<Option<SecretString>>,
}

#[derive(Debug, thiserror::Error)]
pub enum RmfakecloudProblem {
    #[error("the rmfakecloud address {address:?} is not a URL: {error}")]
    Address {
        address: String,
        error: url::ParseError,
    },
    #[error("talking to rmfakecloud failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("rmfakecloud refused the login for the configured account")]
    LoginRefused,
    #[error("rmfakecloud answered {status} to {path}: {body}")]
    Status {
        path: &'static str,
        status: StatusCode,
        body: String,
    },
    #[error("rmfakecloud already holds this document as {document_id}")]
    AlreadyUploaded { document_id: String },
    #[error(transparent)]
    Library(#[from] LibraryProblem),
}

#[derive(Debug, Deserialize)]
pub struct UploadedDocument {
    #[serde(rename = "ID")]
    pub id: DocumentId,
    #[serde(rename = "Name")]
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct CreatedFolder {
    #[serde(rename = "ID")]
    pub id: DocumentId,
}

#[derive(Deserialize)]
struct ConflictBody {
    #[serde(rename = "docId")]
    document_id: String,
}

impl Rmfakecloud {
    pub fn new(settings: Settings, account: Account) -> Result<Self, RmfakecloudProblem> {
        let address = if settings.base_url.ends_with('/') {
            settings.base_url
        } else {
            format!("{}/", settings.base_url)
        };
        let base_url =
            Url::parse(&address).map_err(|error| RmfakecloudProblem::Address { address, error })?;
        Ok(Self {
            client: Client::new(),
            base_url,
            account,
            session_token: Mutex::new(None),
        })
    }

    fn url(&self, path: &str) -> Result<Url, RmfakecloudProblem> {
        self.base_url
            .join(path)
            .map_err(|error| RmfakecloudProblem::Address {
                address: format!("{}{path}", self.base_url),
                error,
            })
    }

    async fn log_in(&self) -> Result<SecretString, RmfakecloudProblem> {
        let response = self
            .client
            .post(self.url(LOGIN_PATH)?)
            .json(&serde_json::json!({
                "email": self.account.username,
                "password": self.account.password.expose_secret(),
            }))
            .send()
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(RmfakecloudProblem::LoginRefused);
        }
        let response = expect_success(LOGIN_PATH, response).await?;
        Ok(SecretString::from(response.text().await?))
    }

    async fn send(
        &self,
        build: impl Fn(&Client) -> Result<RequestBuilder, RmfakecloudProblem>,
    ) -> Result<Response, RmfakecloudProblem> {
        let mut session_token = self.session_token.lock().await;
        let token = match session_token.as_ref() {
            Some(token) => token.clone(),
            None => self.log_in().await?,
        };
        let response = build(&self.client)?
            .bearer_auth(token.expose_secret())
            .send()
            .await?;
        if response.status() != StatusCode::UNAUTHORIZED {
            *session_token = Some(token);
            return Ok(response);
        }
        let fresh_token = self.log_in().await?;
        let response = build(&self.client)?
            .bearer_auth(fresh_token.expose_secret())
            .send()
            .await?;
        *session_token = Some(fresh_token);
        Ok(response)
    }

    pub async fn library(&self) -> Result<Library, RmfakecloudProblem> {
        let url = self.url(DOCUMENTS_PATH)?;
        let response = self
            .send(|client| Ok(client.request(Method::GET, url.clone())))
            .await?;
        let tree: RawTree = expect_success(DOCUMENTS_PATH, response)
            .await?
            .json()
            .await?;
        Ok(Library::try_from(tree)?)
    }

    pub async fn document_archive(&self, id: DocumentId) -> Result<Vec<u8>, RmfakecloudProblem> {
        let mut url = self.url(&format!("{DOCUMENTS_PATH}/{id}"))?;
        url.query_pairs_mut()
            .append_pair(RMDOC_EXPORT.0, RMDOC_EXPORT.1);
        let response = self
            .send(|client| Ok(client.request(Method::GET, url.clone())))
            .await?;
        let bytes = expect_success(DOCUMENTS_PATH, response)
            .await?
            .bytes()
            .await?;
        Ok(bytes.to_vec())
    }

    pub async fn upload(
        &self,
        file: &UploadFile,
        folder: Option<DocumentId>,
    ) -> Result<Vec<UploadedDocument>, RmfakecloudProblem> {
        let url = self.url(UPLOAD_PATH)?;
        let parent = folder.map_or_else(|| ROOT_FOLDER.to_owned(), |id| id.to_string());
        let response = self
            .send(|client| {
                let form = Form::new().text("parent", parent.clone()).part(
                    "file",
                    Part::bytes(file.bytes.clone()).file_name(file.name.to_string()),
                );
                Ok(client.request(Method::POST, url.clone()).multipart(form))
            })
            .await?;
        if response.status() == StatusCode::CONFLICT {
            let conflict: ConflictBody = response.json().await?;
            return Err(RmfakecloudProblem::AlreadyUploaded {
                document_id: conflict.document_id,
            });
        }
        Ok(expect_success(UPLOAD_PATH, response).await?.json().await?)
    }

    pub async fn apply(&self, change: &Change) -> Result<(), RmfakecloudProblem> {
        let url = self.url(DOCUMENTS_PATH)?;
        let body = serde_json::json!({
            "documentId": change.id.to_string(),
            "parentId": change.placement.parent_id(),
            "name": change.name,
        });
        let response = self
            .send(|client| Ok(client.request(Method::PUT, url.clone()).json(&body)))
            .await?;
        expect_success(DOCUMENTS_PATH, response).await?;
        self.notify_tablet().await
    }

    pub async fn create_folder(
        &self,
        folder: &NewFolder,
    ) -> Result<CreatedFolder, RmfakecloudProblem> {
        let url = self.url(FOLDERS_PATH)?;
        let body = serde_json::json!({
            "name": folder.name.as_str(),
            "parentId": folder.placement.parent_id(),
        });
        let response = self
            .send(|client| Ok(client.request(Method::POST, url.clone()).json(&body)))
            .await?;
        let created = expect_success(FOLDERS_PATH, response).await?.json().await?;
        self.notify_tablet().await?;
        Ok(created)
    }

    async fn notify_tablet(&self) -> Result<(), RmfakecloudProblem> {
        let url = self.url(SYNC_PATH)?;
        let response = self
            .send(|client| Ok(client.request(Method::GET, url.clone())))
            .await?;
        expect_success(SYNC_PATH, response).await.map(drop)
    }
}

async fn expect_success(
    path: &'static str,
    response: Response,
) -> Result<Response, RmfakecloudProblem> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await?;
    Err(RmfakecloudProblem::Status { path, status, body })
}
