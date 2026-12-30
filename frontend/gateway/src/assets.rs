use crate::{
    Gateway, article, origin,
    responses::{redirect, security_headers},
    routes::public_shell,
};
use http::{Method, Request, StatusCode, header};
use http_body::Body;
use http_body_util::BodyExt;
use pingora::prelude::*;
use tower::ServiceExt;
use tower_http::services::ServeFile;

impl Gateway {
    pub(crate) async fn serve_public(&self, session: &mut Session, path: &str) -> Result<bool> {
        let incoming = session.req_header();
        let method = &incoming.method;
        if matches!(*method, Method::GET | Method::HEAD)
            && let Some(shell) = public_shell(path)
        {
            if path.len() > 1 && path.ends_with('/') && !path.starts_with("//") {
                let mut location = path.trim_end_matches('/').to_owned();
                if let Some(query) = incoming.uri.query() {
                    location.push('?');
                    location.push_str(query);
                }
                return redirect(session, location).await;
            }
            if let Some(detail) = article::route(path) {
                return self.serve_detail(session, path, shell, detail).await;
            }
        }
        self.serve_file(session, path).await
    }

    async fn serve_detail(
        &self,
        session: &mut Session,
        path: &str,
        shell: &str,
        detail: article::Detail<'_>,
    ) -> Result<bool> {
        let client = session
            .client_addr()
            .and_then(|addr| addr.as_inet())
            .map(std::net::SocketAddr::ip);
        let result = article::lookup(&self.upstream, detail, client).await;
        let (status, html) = match result {
            article::Lookup::Moved(slug) => {
                return redirect(
                    session,
                    format!("{}/{}/{slug}", detail.prefix, detail.section),
                )
                .await;
            }
            result => {
                let template = tokio::fs::read_to_string(self.static_root.join(shell))
                    .await
                    .map_err(|e| {
                        Error::because(ErrorType::ReadError, "article shell unavailable", e)
                    })?;
                result.render(origin::apply(template, self.site_origin.as_deref(), false))
            }
        };
        self.serve_text(session, path, status, html, "text/html; charset=utf-8")
            .await
    }

    async fn serve_text(
        &self,
        session: &mut Session,
        path: &str,
        status: StatusCode,
        html: String,
        kind: &'static str,
    ) -> Result<bool> {
        let mut response = ResponseHeader::build(status, Some(12))?;
        response.insert_header(header::CONTENT_TYPE, kind)?;
        response.insert_header(header::CACHE_CONTROL, "no-store")?;
        if status == StatusCode::TOO_MANY_REQUESTS {
            response.insert_header(header::RETRY_AFTER, "60")?;
        }
        response.set_content_length(html.len())?;
        security_headers(&mut response, &self.public_scheme, path)?;
        let head = session.req_header().method == Method::HEAD;
        session
            .write_response_header(Box::new(response), head)
            .await?;
        if !head {
            session.write_response_body(Some(html.into()), true).await?;
        }
        Ok(true)
    }

    async fn serve_file(&self, session: &mut Session, path: &str) -> Result<bool> {
        let incoming = session.req_header();
        let method = incoming.method.clone();
        let mut request = Request::new(());
        *request.method_mut() = method.clone();
        *request.uri_mut() = incoming.uri.clone();
        *request.headers_mut() = incoming.headers.clone();
        // A transformed representation has its own length and validator.
        // Assets keep ServeDir's original Range and conditional semantics.
        let rewrite = self.rewrites(&method, path);
        if rewrite {
            *request.method_mut() = Method::GET;
            request.headers_mut().clear();
        }

        let mut response = self
            .files
            .clone()
            .oneshot(request.clone())
            .await
            .unwrap_or_else(|never| match never {});
        if response.status() == StatusCode::NOT_FOUND {
            if let Some(shell) = public_shell(path) {
                response = ServeFile::new(self.static_root.join(shell))
                    .oneshot(request)
                    .await
                    .unwrap_or_else(|never| match never {});
            } else {
                // 条件请求和 Range 不应改变缺失路由的 404 状态。
                request.headers_mut().clear();
                response = ServeFile::new(self.static_root.join("404.html"))
                    .oneshot(request)
                    .await
                    .unwrap_or_else(|never| match never {});
                *response.status_mut() = StatusCode::NOT_FOUND;
            }
        }

        if rewrite && let Some(kind) = text_kind(response.headers(), path) {
            let status = response.status();
            let bytes = http_body_util::Limited::new(response.into_body(), 4 * 1024 * 1024)
                .collect()
                .await
                .map_err(|_| Error::explain(ErrorType::ReadError, "failed to read site metadata"))?
                .to_bytes();
            let body = String::from_utf8(bytes.to_vec())
                .map_err(|e| Error::because(ErrorType::ReadError, "invalid site metadata", e))?;
            let body = origin::apply(body, self.site_origin.as_deref(), path == "/robots.txt");
            return self.serve_text(session, path, status, body, kind).await;
        }
        self.stream_file(session, path, method, response).await
    }

    fn rewrites(&self, method: &Method, path: &str) -> bool {
        self.site_origin.is_some()
            && matches!(*method, Method::GET | Method::HEAD)
            && (path == "/robots.txt"
                || path.ends_with(".html")
                || !path.rsplit('/').next().unwrap_or_default().contains('.'))
    }

    async fn stream_file(
        &self,
        session: &mut Session,
        path: &str,
        method: Method,
        response: http::Response<tower_http::services::fs::ServeFileSystemResponseBody>,
    ) -> Result<bool> {
        let (parts, mut body) = response.into_parts();
        let cache = if path.starts_with("/_astro/")
            && matches!(
                parts.status,
                StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED
            ) {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        let mut response = ResponseHeader::build(parts.status, Some(parts.headers.len() + 10))?;
        for (name, value) in &parts.headers {
            response.append_header(name, value)?;
        }
        response.insert_header(header::CACHE_CONTROL, cache)?;
        security_headers(&mut response, &self.public_scheme, path)?;

        let no_body = method == Method::HEAD || body.is_end_stream();
        session
            .write_response_header(Box::new(response), no_body)
            .await?;
        if !no_body {
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(|error| {
                    Error::because(ErrorType::ReadError, "static file read failed", error)
                })?;
                if let Ok(data) = frame.into_data() {
                    session.write_response_body(Some(data), false).await?;
                }
            }
            session.write_response_body(None, true).await?;
        }
        Ok(true)
    }
}

fn text_kind(headers: &http::HeaderMap, path: &str) -> Option<&'static str> {
    let kind = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    if kind.starts_with("text/html") {
        Some("text/html; charset=utf-8")
    } else if path == "/robots.txt" && kind.starts_with("text/plain") {
        Some("text/plain; charset=utf-8")
    } else {
        None
    }
}
