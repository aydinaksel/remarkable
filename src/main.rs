mod archive;
mod brief;
mod epub;
mod http;
mod library;
mod lines;
mod organise;
mod pdf_page;
mod render;
mod rmfakecloud;
mod server;
mod upload;

use std::path::PathBuf;
use std::process::ExitCode;

use secrecy::SecretString;
use tracing::{Level, event};

use crate::rmfakecloud::{Account, Rmfakecloud, RmfakecloudProblem};
use crate::server::RemarkableServer;

const LOG_FILTER: &str = "info,hyper=warn,h2=warn";
const SETTINGS_FILE_VARIABLE: &str = "REMARKABLE_MCP_SETTINGS_FILE";
const CREDENTIALS_DIRECTORY_VARIABLE: &str = "CREDENTIALS_DIRECTORY";
const USERNAME_CREDENTIAL: &str = "rmfakecloud-username";
const PASSWORD_CREDENTIAL: &str = "rmfakecloud-password";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    rmfakecloud: rmfakecloud::Settings,
    http: http::Settings,
}

#[derive(Debug, thiserror::Error)]
enum StartupError {
    #[error("{0} is not set")]
    MissingVariable(&'static str),
    #[error("reading {path}: {error}")]
    Read {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("the settings file: {0}")]
    Settings(#[from] toml::de::Error),
    #[error("the credential {0} is empty")]
    EmptyCredential(&'static str),
    #[error(transparent)]
    Rmfakecloud(#[from] RmfakecloudProblem),
    #[error("the HTTP server: {0}")]
    Http(#[from] std::io::Error),
}

#[tokio::main]
async fn main() -> ExitCode {
    let _logging = match service_telemetry::logging::init(LOG_FILTER) {
        Ok(logging) => logging,
        Err(error) => {
            eprintln!("setting up logging failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            event!(
                name: "mcp_server.run.failure",
                Level::ERROR,
                error.message = %error,
                "the MCP server stopped: {{error.message}}",
            );
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), StartupError> {
    let settings_path = std::env::var_os(SETTINGS_FILE_VARIABLE)
        .map(PathBuf::from)
        .ok_or(StartupError::MissingVariable(SETTINGS_FILE_VARIABLE))?;
    let settings: Settings = toml::from_str(&read(&settings_path)?)?;
    let credentials = std::env::var_os(CREDENTIALS_DIRECTORY_VARIABLE)
        .map(PathBuf::from)
        .ok_or(StartupError::MissingVariable(
            CREDENTIALS_DIRECTORY_VARIABLE,
        ))?;
    let account = Account {
        username: credential(&credentials, USERNAME_CREDENTIAL)?,
        password: SecretString::from(credential(&credentials, PASSWORD_CREDENTIAL)?),
    };
    let rmfakecloud = Rmfakecloud::new(settings.rmfakecloud, account)?;
    Ok(http::serve(RemarkableServer::new(rmfakecloud), settings.http).await?)
}

fn read(path: &PathBuf) -> Result<String, StartupError> {
    std::fs::read_to_string(path).map_err(|error| StartupError::Read {
        path: path.clone(),
        error,
    })
}

fn credential(directory: &std::path::Path, name: &'static str) -> Result<String, StartupError> {
    let value = read(&directory.join(name))?
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    if value.is_empty() {
        return Err(StartupError::EmptyCredential(name));
    }
    Ok(value)
}
