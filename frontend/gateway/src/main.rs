#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::{
    env,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    path::PathBuf,
    time::Duration,
};

use async_trait::async_trait;
use http::{Method, StatusCode, header};
use pingora::{modules::http::compression::ResponseCompression, prelude::*};

mod article;
mod assets;
mod responses;
mod routes;
mod security;

use responses::reject;
use routes::is_upstream;
use tower_http::services::ServeDir;

struct Gateway {
    static_root: PathBuf,
    files: ServeDir,
    upstream: String,
    public_scheme: String,
    security: security::SecurityPolicy,
    limiter: security::RateLimiter,
}

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = ();

    fn new_ctx(&self) -> Self::CTX {}

    async fn early_request_filter(&self, session: &mut Session, _: &mut ()) -> Result<()> {
        let req = session.req_header();
        if !is_upstream(req.uri.path())
            && req.method == Method::GET
            && !req.headers.contains_key(header::RANGE)
            && let Some(compression) = session
                .downstream_modules_ctx
                .get_mut::<ResponseCompression>()
        {
            compression.adjust_level(3);
        }
        Ok(())
    }

    async fn request_filter(&self, session: &mut Session, _: &mut ()) -> Result<bool> {
        if let Some(status) = self.reject_status(session) {
            let retry = (status == StatusCode::TOO_MANY_REQUESTS).then_some("60");
            return reject(session, status, &self.public_scheme, retry).await;
        }
        let path = session.req_header().uri.path();
        if is_upstream(path) {
            return Ok(false);
        }
        let path = path.to_owned();
        self.serve_public(session, &path).await
    }

    async fn upstream_peer(&self, _: &mut Session, _: &mut ()) -> Result<Box<HttpPeer>> {
        // 按请求解析服务名，让 Docker 中重建的后端可换地址。
        let address = tokio::net::lookup_host(&self.upstream)
            .await
            .map_err(|error| {
                Error::because(
                    ErrorType::ConnectError,
                    "could not resolve API upstream",
                    error,
                )
            })?
            .next()
            .ok_or_else(|| {
                Error::explain(ErrorType::ConnectError, "API upstream has no address")
            })?;
        let mut peer = HttpPeer::new(address, false, String::new());
        peer.options.connection_timeout = Some(Duration::from_secs(5));
        Ok(Box::new(peer))
    }

    async fn upstream_request_filter(
        &self,
        session: &mut Session,
        upstream: &mut RequestHeader,
        _: &mut (),
    ) -> Result<()> {
        for name in [
            "forwarded",
            "x-forwarded-for",
            "x-forwarded-host",
            "x-forwarded-port",
            "x-real-ip",
        ] {
            upstream.remove_header(name);
        }
        upstream.insert_header("x-forwarded-proto", self.public_scheme.as_str())?;
        if let Some(ip) = self.client_ip(session) {
            let ip = ip.to_string();
            upstream.insert_header("x-forwarded-for", &ip)?;
            upstream.insert_header("x-real-ip", &ip)?;
        }
        Ok(())
    }

    async fn upstream_response_filter(
        &self,
        _session: &mut Session,
        upstream_response: &mut ResponseHeader,
        _: &mut (),
    ) -> Result<()> {
        upstream_response.remove_header("server");
        upstream_response.remove_header("x-powered-by");
        if self.public_scheme == "https" {
            upstream_response.insert_header(
                header::STRICT_TRANSPORT_SECURITY,
                "max-age=31536000; includeSubDomains",
            )?;
        }
        Ok(())
    }
}

impl Gateway {
    fn client_ip(&self, session: &Session) -> Option<IpAddr> {
        let peer = session.client_addr()?.as_inet()?.ip();
        Some(self.security.client_ip(&session.req_header().headers, peer))
    }

    fn reject_status(&self, session: &Session) -> Option<StatusCode> {
        let client_ip = self.client_ip(session);
        if client_ip.is_some_and(|ip| self.security.is_blocked_ip(ip)) {
            return Some(StatusCode::FORBIDDEN);
        }
        let incoming = session.req_header();
        let path = incoming.uri.path();
        if let Some(status) = security::check_exploit(
            &incoming.method,
            &incoming.uri.to_string(),
            path,
            incoming.uri.query(),
        ) {
            return Some(status);
        }
        if self
            .security
            .is_blocked_user_agent(&incoming.method, path, &incoming.headers)
        {
            return Some(StatusCode::FORBIDDEN);
        }
        // Per-IP rate limiting (stricter bucket on scrape-sensitive endpoints)
        if let Some(client_ip) = client_ip {
            let general_ok = self.limiter.allow(
                &format!("all:{client_ip}"),
                self.security.rate_limit_per_min,
            );
            let sensitive_ok = !security::is_scrape_sensitive_path(path)
                || self.limiter.allow(
                    &format!("sensitive:{client_ip}"),
                    self.security.sensitive_rate_limit_per_min,
                );
            if !general_ok || !sensitive_ok {
                return Some(StatusCode::TOO_MANY_REQUESTS);
            }
        }
        (!self.security.check_hotlink(path, &incoming.headers)).then_some(StatusCode::FORBIDDEN)
    }
}

fn probe_gateway(mut bind: SocketAddr) -> std::io::Result<()> {
    if bind.ip().is_unspecified() {
        let loopback = if bind.is_ipv4() {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        };
        bind.set_ip(loopback);
    }
    let timeout = Duration::from_secs(2);
    let mut socket = TcpStream::connect_timeout(&bind, timeout)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    write!(
        socket,
        "HEAD / HTTP/1.1\r\nHost: {bind}\r\nConnection: close\r\n\r\n"
    )?;
    let mut status = [0; b"HTTP/1.1 200 ".len()];
    socket.read_exact(&mut status)?;
    if &status != b"HTTP/1.1 200 " {
        return Err(std::io::Error::other("unexpected gateway HTTP status"));
    }
    Ok(())
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let bind: SocketAddr = env::var("BLOG_GATEWAY_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8080".into())
        .parse()?;
    if env::args().nth(1).as_deref() == Some("--healthcheck") {
        return Ok(probe_gateway(bind)?);
    }
    env_logger::init();
    let static_root = PathBuf::from(
        env::var_os("BLOG_GATEWAY_STATIC_ROOT").unwrap_or_else(|| "/var/www/blog".into()),
    );
    let upstream = env::var("BLOG_GATEWAY_UPSTREAM").unwrap_or_else(|_| "app:8080".into());
    let public_scheme = env::var("BLOG_GATEWAY_PUBLIC_SCHEME").unwrap_or_else(|_| "http".into());
    if !matches!(public_scheme.as_str(), "http" | "https") {
        return Err("BLOG_GATEWAY_PUBLIC_SCHEME must be http or https".into());
    }
    let gateway = Gateway {
        files: ServeDir::new(&static_root).redirect_to_trailing_slash(false),
        static_root,
        upstream,
        public_scheme,
        security: security::SecurityPolicy::from_env()?,
        limiter: security::RateLimiter::new(),
    };
    let mut server = Server::new(None)?;
    server.bootstrap();
    let mut service = http_proxy_service(&server.configuration, gateway);
    service.add_tcp(&bind.to_string());
    server.add_service(service);
    server.run_forever();
}
