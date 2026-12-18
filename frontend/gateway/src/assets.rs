use crate::{
    Gateway, article,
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
            if let Some((prefix, slug)) = article::route(path) {
                return self.serve_article(session, path, shell, prefix, slug).await;
            }
        }
        self.serve_file(session, path).await
    }

    async fn serve_article(
        &self,
        session: &mut Session,
        path: &str,
        shell: &str,
        prefix: &str,
        slug: &str,
    ) -> Result<bool> {
        let result = article::lookup(&self.upstream, slug).await;
        let (status, html) = match result {
            article::Lookup::Moved(slug) => {
                return redirect(session, format!("{prefix}/articles/{slug}")).await;
            }
            result => {
                let template = tokio::fs::read_to_string(self.static_root.join(shell))
                    .await
                    .map_err(|e| {
                        Error::because(ErrorType::ReadError, "article shell unavailable", e)
                    })?;
                result.render(template)
            }
        };
        let mut response = ResponseHeader::build(status, Some(12))?;
        response.insert_header(header::CONTENT_TYPE, "text/html; charset=utf-8")?;
        response.insert_header(header::CACHE_CONTROL, "no-store")?;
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
