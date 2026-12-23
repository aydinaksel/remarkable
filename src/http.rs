use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::{Level, event};

use crate::server::{CallerIdentity, RemarkableServer};

const MCP_PATH: &str = "/mcp";

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub listen_address: SocketAddr,
    pub host: String,
    pub trusted_proxy_address: IpAddr,
    pub identity_header: String,
    pub allowed_identities: BTreeSet<String>,
}

struct AccessPolicy {
    trusted_proxy_address: IpAddr,
    identity_header: String,
    allowed_identities: BTreeSet<String>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum Refusal {
    #[error("{0} is not the proxy, and only the proxy may connect")]
    UntrustedPeer(IpAddr),
    #[error("the proxy did not identify the caller")]
    NoIdentity,
    #[error("{0} may not use the reMarkable library")]
    IdentityNotAllowed(String),
}

impl AccessPolicy {
    fn admit(&self, peer: IpAddr, headers: &HeaderMap) -> Result<CallerIdentity, Refusal> {
        if peer != self.trusted_proxy_address {
            return Err(Refusal::UntrustedPeer(peer));
        }
        let identity = headers
            .get(self.identity_header.as_str())
            .and_then(|value| value.to_str().ok())
            .filter(|identity| !identity.is_empty())
            .ok_or(Refusal::NoIdentity)?;
        if !self.allowed_identities.contains(identity) {
            return Err(Refusal::IdentityNotAllowed(identity.to_owned()));
        }
        Ok(CallerIdentity(identity.to_owned()))
    }
}

async fn admit_caller(
    State(access): State<Arc<AccessPolicy>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    match access.admit(peer.ip(), request.headers()) {
        Ok(identity) => {
            request.extensions_mut().insert(identity);
            next.run(request).await
        }
        Err(refusal) => {
            event!(
                name: "mcp_server.request.refused",
                Level::WARN,
                error.message = %refusal,
                "refused a request: {{error.message}}",
            );
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub async fn serve(server: RemarkableServer, settings: Settings) -> Result<(), std::io::Error> {
    let access = Arc::new(AccessPolicy {
        trusted_proxy_address: settings.trusted_proxy_address,
        identity_header: settings.identity_header,
        allowed_identities: settings.allowed_identities,
    });
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_allowed_hosts(vec![settings.host.clone()]);
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let router = Router::new()
        .nest_service(MCP_PATH, service)
        .layer(middleware::from_fn_with_state(access, admit_caller));

    let listener = TcpListener::bind(settings.listen_address).await?;
    event!(
        name: "mcp_server.http.listening",
        Level::INFO,
        listen_address = %settings.listen_address,
        host = %settings.host,
        "serving {MCP_PATH} for {{host}} on {{listen_address}}",
    );
    let mut terminate = signal(SignalKind::terminate())?;
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        terminate.recv().await;
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::net::{IpAddr, Ipv4Addr};

    use axum::http::{HeaderMap, HeaderValue};

    use super::{AccessPolicy, Refusal};
    use crate::server::CallerIdentity;

    const PROXY: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    const STRANGER: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7));
    const IDENTITY_HEADER: &str = "x-caller-identity";
    const CONFIGURED_IDENTITY_HEADER: &str = "X-Caller-Identity";

    fn policy() -> AccessPolicy {
        AccessPolicy {
            trusted_proxy_address: PROXY,
            identity_header: CONFIGURED_IDENTITY_HEADER.to_owned(),
            allowed_identities: BTreeSet::from(["aydin".to_owned()]),
        }
    }

    fn headers_with_identity(identity: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(IDENTITY_HEADER, HeaderValue::from_static(identity));
        headers
    }

    #[test]
    fn an_allowed_identity_through_the_proxy_is_admitted() {
        assert_eq!(
            policy().admit(PROXY, &headers_with_identity("aydin")),
            Ok(CallerIdentity("aydin".to_owned()))
        );
    }

    #[test]
    fn a_connection_that_skips_the_proxy_is_refused_whatever_it_claims() {
        assert_eq!(
            policy().admit(STRANGER, &headers_with_identity("aydin")),
            Err(Refusal::UntrustedPeer(STRANGER))
        );
    }

    #[test]
    fn a_request_without_an_identity_is_refused() {
        assert_eq!(
            policy().admit(PROXY, &HeaderMap::new()),
            Err(Refusal::NoIdentity)
        );
    }

    #[test]
    fn an_identity_outside_the_allowed_list_is_refused() {
        assert_eq!(
            policy().admit(PROXY, &headers_with_identity("someone")),
            Err(Refusal::IdentityNotAllowed("someone".to_owned()))
        );
    }
}
