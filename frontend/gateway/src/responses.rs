use crate::security;
use http::{StatusCode, header};
use pingora::prelude::*;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
    font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'self'; \
    frame-ancestors 'none'; object-src 'none'";

const PERMISSIONS_POLICY: &str = "geolocation=(), microphone=(), camera=(), payment=(), usb=()";

pub(crate) fn security_headers(
    response: &mut ResponseHeader,
    public_scheme: &str,
    path: &str,
) -> Result<()> {
    response.insert_header(header::CONTENT_SECURITY_POLICY, CSP)?;
    response.insert_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")?;
    response.insert_header(header::REFERRER_POLICY, "strict-origin-when-cross-origin")?;
    response.insert_header(header::X_FRAME_OPTIONS, "DENY")?;
    response.insert_header("permissions-policy", PERMISSIONS_POLICY)?;
    response.insert_header("cross-origin-opener-policy", "same-origin")?;
    response.insert_header("cross-origin-resource-policy", "same-origin")?;
    if public_scheme == "https" {
        response.insert_header(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000; includeSubDomains",
        )?;
    }
    if security::is_noindex_frontend_path(path) {
        response.insert_header("x-robots-tag", "noindex, nofollow, noarchive")?;
    }
    Ok(())
}

pub(crate) async fn reject(
    session: &mut Session,
    status: StatusCode,
    public_scheme: &str,
    retry_after: Option<&str>,
) -> Result<bool> {
    let mut response = ResponseHeader::build(status, Some(10))?;
    response.insert_header(header::CONTENT_TYPE, "text/plain; charset=utf-8")?;
    response.insert_header(header::CACHE_CONTROL, "no-store")?;
    if let Some(seconds) = retry_after {
        response.insert_header(header::RETRY_AFTER, seconds)?;
    }
    security_headers(&mut response, public_scheme, "/")?;
    response.set_content_length(0)?;
    session
        .write_response_header(Box::new(response), true)
        .await?;
    Ok(true)
}

pub(crate) async fn redirect(session: &mut Session, location: String) -> Result<bool> {
    let mut response = ResponseHeader::build(StatusCode::PERMANENT_REDIRECT, Some(2))?;
    response.insert_header(header::LOCATION, location)?;
    response.set_content_length(0)?;
    session
        .write_response_header(Box::new(response), true)
        .await?;
    Ok(true)
}
