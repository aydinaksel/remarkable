use std::sync::Arc;

use axum::http::request::Parts;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
    Implementation, ListToolsResult, PaginatedRequestParams, ProtocolVersion, ResultType,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tracing::{Level, event};

use crate::archive::DocumentArchive;
use crate::brief::markdown_to_pdf;
use crate::epub::markdown_to_epub;
use crate::library::{DocumentId, DocumentKind, Library, normalise_folder_path};
use crate::lines::{Page, parse_page};
use crate::organise::{Change, OrganiseProblem, move_to_folder, move_to_trash, new_folder, rename};
use crate::pdf_page::draw_pdf_page;
use crate::render::{BACKGROUND_DOTS_PER_INCH, render_png};
use crate::rmfakecloud::Rmfakecloud;
use crate::upload::{DocumentTitle, UploadFile, UploadFileName};

const PNG_MIME_TYPE: &str = "image/png";
const SERVER_INSTRUCTIONS: &str = "\
Aydin's reMarkable tablet library, as synced to rmfakecloud. Find documents with \
list_documents, then use read_document for typed text and highlighted passages, and \
render_page to see a page's handwriting as an image. upload_document and \
upload_markdown put new documents on the tablet, and create_folder, move_to_folder, \
rename and move_to_trash organise it; changes appear after its next sync. \
Every call is logged with the caller's identity.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerIdentity(pub String);

#[derive(Clone)]
pub struct RemarkableServer {
    rmfakecloud: Arc<Rmfakecloud>,
    tools: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListDocumentsRequest {
    #[schemars(
        description = "Case-insensitive text to look for in document names and folder paths. Every document when omitted."
    )]
    query: Option<String>,
    #[schemars(
        description = "Only documents in this folder or beneath it, as a path such as 'Work/Meetings'."
    )]
    folder: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadDocumentRequest {
    #[schemars(description = "The document's id from list_documents.")]
    document_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct RenderPageRequest {
    #[schemars(description = "The document's id from list_documents.")]
    document_id: String,
    #[schemars(description = "Page number, counted from 1 as the tablet shows it.")]
    page: u32,
}

#[derive(Deserialize, JsonSchema)]
pub struct UploadDocumentRequest {
    #[schemars(
        description = "File name ending in .pdf or .epub. The name without its extension becomes the document's title."
    )]
    file_name: String,
    #[schemars(description = "The file's bytes, base64-encoded.")]
    content_base64: String,
    #[schemars(
        description = "Existing folder to put it in, such as 'Work/Reading'. The top level when omitted."
    )]
    folder: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MarkdownFormat {
    #[default]
    Epub,
    Pdf,
}

#[derive(Deserialize, JsonSchema)]
pub struct UploadMarkdownRequest {
    #[schemars(description = "The document's title on the tablet.")]
    title: String,
    #[schemars(description = "The text, in Markdown. Images and raw HTML are left out.")]
    markdown: String,
    #[schemars(
        description = "'epub', the default, reflows to the tablet's font settings and suits reading. 'pdf' lays out fixed pages sized to the tablet with a ruled notes column on the right, for marking up with the pen and reading back with render_page."
    )]
    format: Option<MarkdownFormat>,
    #[schemars(
        description = "Existing folder to put it in, such as 'Work/Reading'. The top level when omitted."
    )]
    folder: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CreateFolderRequest {
    #[schemars(
        description = "The new folder's full path, such as 'Work/Reading'. Every folder above it must already exist."
    )]
    path: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct MoveRequest {
    #[schemars(description = "The id of the document or folder, from list_documents.")]
    id: String,
    #[schemars(
        description = "Existing folder to move it into, such as 'Work/Reading'. The top level when omitted or empty."
    )]
    folder: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct RenameRequest {
    #[schemars(description = "The id of the document or folder, from list_documents.")]
    id: String,
    #[schemars(description = "The new name, without '/'.")]
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TrashRequest {
    #[schemars(description = "The id of the document or folder, from list_documents.")]
    id: String,
}

#[derive(Serialize)]
struct DocumentListing<'a> {
    count: usize,
    documents: Vec<&'a crate::library::Document>,
    folders: Vec<&'a crate::library::Folder>,
}

#[derive(Serialize)]
struct DocumentReading {
    id: DocumentId,
    name: String,
    kind: DocumentKind,
    page_count: usize,
    pages_with_content: Vec<PageReading>,
}

#[derive(Serialize)]
struct PageReading {
    page: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    typed_text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    highlights: Vec<String>,
    handwritten_strokes: usize,
}

struct LoadedDocument {
    name: String,
    kind: DocumentKind,
    archive: DocumentArchive,
}

#[tool_router]
impl RemarkableServer {
    #[tool(
        description = "List the documents in the reMarkable library with their id, folder, kind (notebook, pdf or epub, when rmfakecloud reports it), last change and size, newest first. Filter by text in the name or path, or by folder."
    )]
    async fn list_documents(
        &self,
        parameters: Parameters<ListDocumentsRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let input = format!("query {:?}, folder {:?}", request.query, request.folder);
        let outcome = self.list(request).await;
        finish(&context, "list_documents", &input, outcome)
    }

    #[tool(
        description = "Read a document's typed text, as Markdown, and the passages highlighted on its pages, page by page. Pages with only handwriting are listed with their stroke count: look at them with render_page. For a PDF or EPUB, source_page is the page of the original file."
    )]
    async fn read_document(
        &self,
        parameters: Parameters<ReadDocumentRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let outcome = self.read(&request.document_id).await;
        finish(&context, "read_document", &request.document_id, outcome)
    }

    #[tool(
        description = "Draw one page as a PNG image: handwriting and highlights, and for a PDF the page beneath them, so marks can be read in context. Typed text in notebooks is not drawn, and neither is an EPUB's text: use read_document for those."
    )]
    async fn render_page(
        &self,
        parameters: Parameters<RenderPageRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, String> {
        let request = parameters.0;
        let input = format!("{} page {}", request.document_id, request.page);
        let outcome = self.render(&request.document_id, request.page).await;
        finish(&context, "render_page", &input, outcome)
    }

    #[tool(
        description = "Put a PDF or EPUB file on the tablet, in an existing folder or at the top level. It appears after the tablet's next sync."
    )]
    async fn upload_document(
        &self,
        parameters: Parameters<UploadDocumentRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let input = format!("{} into {:?}", request.file_name, request.folder);
        let outcome = self.upload_file(request).await;
        finish(&context, "upload_document", &input, outcome)
    }

    #[tool(
        description = "Turn Markdown into a document on the tablet: an EPUB to read, or a PDF with a notes column to mark up with the pen, such as a daily brief. It appears after the tablet's next sync."
    )]
    async fn upload_markdown(
        &self,
        parameters: Parameters<UploadMarkdownRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let input = format!("{:?} into {:?}", request.title, request.folder);
        let outcome = self.upload_markdown_text(request).await;
        finish(&context, "upload_markdown", &input, outcome)
    }

    #[tool(
        description = "Create a folder on the tablet. Every folder above it must already exist."
    )]
    async fn create_folder(
        &self,
        parameters: Parameters<CreateFolderRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let outcome = self.create_folder_at(&request.path).await;
        finish(&context, "create_folder", &request.path, outcome)
    }

    #[tool(
        description = "Move a document or folder into another folder, or to the top level. A folder cannot move into itself."
    )]
    async fn move_to_folder(
        &self,
        parameters: Parameters<MoveRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let destination = request.folder.unwrap_or_default();
        let input = format!("{} into {destination:?}", request.id);
        let outcome = self
            .organise(&request.id, |library, id| {
                move_to_folder(library, id, &destination)
            })
            .await;
        finish(&context, "move_to_folder", &input, outcome)
    }

    #[tool(description = "Rename a document or folder, leaving it where it is.")]
    async fn rename(
        &self,
        parameters: Parameters<RenameRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let input = format!("{} to {:?}", request.id, request.name);
        let name = request.name;
        let outcome = self
            .organise(&request.id, |library, id| rename(library, id, name))
            .await;
        finish(&context, "rename", &input, outcome)
    }

    #[tool(
        description = "Move a document or folder to the tablet's trash, where it can be restored on the tablet until the trash is emptied. Nothing is deleted outright."
    )]
    async fn move_to_trash(
        &self,
        parameters: Parameters<TrashRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let request = parameters.0;
        let outcome = self.organise(&request.id, move_to_trash).await;
        finish(&context, "move_to_trash", &request.id, outcome)
    }
}

impl RemarkableServer {
    pub fn new(rmfakecloud: Rmfakecloud) -> Self {
        Self {
            rmfakecloud: Arc::new(rmfakecloud),
            tools: Self::tool_router(),
        }
    }

    async fn library(&self) -> Result<Library, String> {
        self.rmfakecloud
            .library()
            .await
            .map_err(|problem| problem.to_string())
    }

    async fn list(&self, request: ListDocumentsRequest) -> Result<String, String> {
        let library = self.library().await?;
        let query = request.query.map(|query| query.trim().to_lowercase());
        let folder = request.folder.map(|folder| normalise_folder_path(&folder));
        if let Some(folder) = folder.as_deref().filter(|folder| !folder.is_empty()) {
            library
                .folder(folder)
                .map_err(|problem| problem.to_string())?;
        }
        let mut documents: Vec<&crate::library::Document> = library
            .documents
            .iter()
            .filter(|document| {
                folder.as_deref().is_none_or(|folder| {
                    folder.is_empty()
                        || document.folder == folder
                        || document.folder.starts_with(&format!("{folder}/"))
                })
            })
            .filter(|document| {
                query.as_deref().is_none_or(|query| {
                    document.name.to_lowercase().contains(query)
                        || document.folder.to_lowercase().contains(query)
                })
            })
            .collect();
        documents.sort_by_key(|document| std::cmp::Reverse(document.last_modified));
        let mut folders: Vec<&crate::library::Folder> = library
            .folders
            .iter()
            .filter(|listed| {
                folder.as_deref().is_none_or(|folder| {
                    folder.is_empty() || listed.path.starts_with(&format!("{folder}/"))
                })
            })
            .filter(|listed| {
                query
                    .as_deref()
                    .is_none_or(|query| listed.path.to_lowercase().contains(query))
            })
            .collect();
        folders.sort_by(|left, right| left.path.cmp(&right.path));
        to_json(&DocumentListing {
            count: documents.len(),
            documents,
            folders,
        })
    }

    async fn organise(
        &self,
        id: &str,
        plan: impl FnOnce(&Library, DocumentId) -> Result<Change, OrganiseProblem>,
    ) -> Result<String, String> {
        let id = DocumentId::try_from(id.to_owned()).map_err(|problem| problem.to_string())?;
        let library = self.library().await?;
        let change = plan(&library, id).map_err(|problem| problem.to_string())?;
        self.rmfakecloud
            .apply(&change)
            .await
            .map_err(|problem| problem.to_string())?;
        Ok(format!(
            "{} The tablet shows it after its next sync.",
            change.description
        ))
    }

    async fn create_folder_at(&self, path: &str) -> Result<String, String> {
        let library = self.library().await?;
        let folder = new_folder(&library, path).map_err(|problem| problem.to_string())?;
        let created = self
            .rmfakecloud
            .create_folder(&folder)
            .await
            .map_err(|problem| problem.to_string())?;
        Ok(format!(
            "Created the folder {:?} as {}. The tablet shows it after its next sync.",
            folder.path, created.id
        ))
    }

    async fn load(&self, document_id: &str) -> Result<(DocumentId, LoadedDocument), String> {
        let id =
            DocumentId::try_from(document_id.to_owned()).map_err(|problem| problem.to_string())?;
        let library = self.library().await?;
        let document = library
            .document(id)
            .ok_or_else(|| format!("the library holds no document {id}"))?;
        let bytes = self
            .rmfakecloud
            .document_archive(id)
            .await
            .map_err(|problem| problem.to_string())?;
        let archive = DocumentArchive::parse(bytes).map_err(|problem| problem.to_string())?;
        Ok((
            id,
            LoadedDocument {
                name: document.name.clone(),
                kind: archive.kind,
                archive,
            },
        ))
    }

    async fn read(&self, document_id: &str) -> Result<String, String> {
        let (id, document) = self.load(document_id).await?;
        let page_count = document.archive.pages.len();
        let mut pages_with_content = Vec::new();
        for (index, archive_page) in document.archive.pages.iter().enumerate() {
            let page_number = index.saturating_add(1);
            let Some(lines) = &archive_page.lines else {
                continue;
            };
            let page =
                parse_page(lines).map_err(|problem| format!("page {page_number}: {problem}"))?;
            let typed_text = page
                .typed_text
                .as_ref()
                .map(crate::lines::TypedText::markdown)
                .filter(|text| !text.trim().is_empty());
            let highlights: Vec<String> = page
                .highlights
                .into_iter()
                .map(|highlight| highlight.text)
                .collect();
            let handwritten_strokes = page.strokes.len();
            if typed_text.is_none() && highlights.is_empty() && handwritten_strokes == 0 {
                continue;
            }
            pages_with_content.push(PageReading {
                page: page_number,
                source_page: archive_page
                    .source_page
                    .map(|source| source.saturating_add(1)),
                typed_text,
                highlights,
                handwritten_strokes,
            });
        }
        to_json(&DocumentReading {
            id,
            name: document.name,
            kind: document.kind,
            page_count,
            pages_with_content,
        })
    }

    async fn render(&self, document_id: &str, page_number: u32) -> Result<CallToolResult, String> {
        let (_, document) = self.load(document_id).await?;
        let page_count = document.archive.pages.len();
        let index = usize::try_from(page_number)
            .ok()
            .and_then(|number| number.checked_sub(1));
        let never_opened_pdf = document.archive.pages.is_empty() && document.archive.pdf.is_some();
        let (source_page, lines) = match index.and_then(|index| document.archive.pages.get(index)) {
            Some(archive_page) => (archive_page.source_page, archive_page.lines.as_ref()),
            None if never_opened_pdf => (page_number.checked_sub(1), None),
            None => {
                return Err(format!(
                    "{} has pages 1 to {page_count}, not page {page_number}",
                    document.name
                ));
            }
        };
        let background = match (&document.archive.pdf, source_page) {
            (Some(pdf), Some(source_page)) => Some(
                draw_pdf_page(pdf, source_page, BACKGROUND_DOTS_PER_INCH)
                    .await
                    .map_err(|problem| format!("page {page_number}: {problem}"))?,
            ),
            _ => None,
        };
        let page = match lines {
            Some(lines) => {
                parse_page(lines).map_err(|problem| format!("page {page_number}: {problem}"))?
            }
            None if background.is_some() => Page::default(),
            None => {
                return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                    "Page {page_number} of {} holds no ink.",
                    document.name
                ))]));
            }
        };
        let png = render_png(&page, background.as_ref())
            .map_err(|problem| format!("page {page_number}: {problem}"))?;
        let beneath = match (document.kind, &background) {
            (DocumentKind::Notebook, _) => String::new(),
            (_, Some(_)) => " The document's own page is drawn beneath the ink.".to_owned(),
            (DocumentKind::Epub, None) => {
                " The book's text is not drawn beneath the ink, because the tablet lays out EPUBs itself.".to_owned()
            }
            (DocumentKind::Pdf, None) => {
                " This page was added on the tablet, so no PDF page lies beneath the ink.".to_owned()
            }
        };
        let position = if never_opened_pdf {
            format!("Page {page_number}")
        } else {
            format!("Page {page_number} of {page_count}")
        };
        Ok(CallToolResult::success(vec![
            ContentBlock::image(BASE64.encode(png), PNG_MIME_TYPE),
            ContentBlock::text(format!(
                "{position} of {}: {} strokes and {} highlights.{beneath}",
                document.name,
                page.strokes.len(),
                page.highlights.len()
            )),
        ]))
    }

    async fn folder_for_upload(
        &self,
        folder: Option<&str>,
    ) -> Result<(Option<DocumentId>, String), String> {
        let path = folder.map(normalise_folder_path).unwrap_or_default();
        if path.is_empty() {
            return Ok((None, "the top level".to_owned()));
        }
        let library = self.library().await?;
        let id = library
            .folder(&path)
            .map_err(|problem| problem.to_string())?;
        Ok((id, path))
    }

    async fn upload_file(&self, request: UploadDocumentRequest) -> Result<String, String> {
        let name =
            UploadFileName::try_from(request.file_name).map_err(|problem| problem.to_string())?;
        let bytes = BASE64
            .decode(request.content_base64.trim())
            .map_err(|problem| format!("content_base64 is not base64: {problem}"))?;
        let file = UploadFile::new(name, bytes).map_err(|problem| problem.to_string())?;
        self.send_upload(&file, request.folder.as_deref()).await
    }

    async fn upload_markdown_text(&self, request: UploadMarkdownRequest) -> Result<String, String> {
        let title =
            DocumentTitle::try_from(request.title).map_err(|problem| problem.to_string())?;
        let file = match request.format.unwrap_or_default() {
            MarkdownFormat::Epub => markdown_to_epub(title, &request.markdown)
                .map_err(|problem| format!("building the EPUB failed: {problem}"))?,
            MarkdownFormat::Pdf => markdown_to_pdf(title, &request.markdown)
                .await
                .map_err(|problem| problem.to_string())?,
        };
        self.send_upload(&file, request.folder.as_deref()).await
    }

    async fn send_upload(&self, file: &UploadFile, folder: Option<&str>) -> Result<String, String> {
        let (folder_id, folder_description) = self.folder_for_upload(folder).await?;
        let uploaded = self
            .rmfakecloud
            .upload(file, folder_id)
            .await
            .map_err(|problem| problem.to_string())?;
        let ids: Vec<String> = uploaded
            .iter()
            .map(|document| format!("{} ({})", document.name, document.id))
            .collect();
        Ok(format!(
            "Uploaded {} to {folder_description} as {}. The tablet shows it after its next sync.",
            file.name,
            ids.join(", ")
        ))
    }
}

impl ServerHandler for RemarkableServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("remarkable", env!("CARGO_PKG_VERSION")))
            .with_instructions(SERVER_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools: self.tools.list_all(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Private),
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if !self.tools.has_route(&request.name) {
            return Err(ErrorData::invalid_params("tool not found", None));
        }
        self.tools
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.get(name).cloned()
    }
}

fn to_json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn caller_identity(context: &RequestContext<RoleServer>) -> Option<String> {
    context
        .extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<CallerIdentity>())
        .map(|identity| identity.0.clone())
}

fn finish<T>(
    context: &RequestContext<RoleServer>,
    tool_name: &'static str,
    input: &str,
    outcome: Result<T, String>,
) -> Result<T, String> {
    let caller = caller_identity(context);
    match &outcome {
        Ok(_) => event!(
            name: "mcp_server.tool.success",
            Level::INFO,
            caller = ?caller,
            tool.name = tool_name,
            tool.input = input,
            "{{caller}} ran {{tool.name}}",
        ),
        Err(error) => event!(
            name: "mcp_server.tool.failure",
            Level::WARN,
            caller = ?caller,
            tool.name = tool_name,
            tool.input = input,
            error.message = %error,
            "{{caller}} ran {{tool.name}}, which failed: {{error.message}}",
        ),
    }
    outcome
}
