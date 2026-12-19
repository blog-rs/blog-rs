//! 邮件发送。
//!
//! `log` 把正文写进日志，开发环境不用 SMTP 也能走完验证链接。
//! `smtp` 只支持明文 SMTP（Mailpit / 内网中继）。需要 TLS 的服务商请把
//! `BLOG_EMAIL_TRANSPORT` 留在 `log`，或在前面放一个明文中继。

use std::time::Duration;

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
};

use crate::config::AuthConfig;

/// 一封只含纯文本的信。正文不得回显用户可控的 HTML。
#[derive(Debug, Clone)]
pub struct Mail {
    /// 收件人。
    pub to: String,
    /// 主题。
    pub subject: String,
    /// 纯文本正文。
    pub body: String,
}

/// 当前配置是否会真正发出（或记录）邮件。
#[must_use]
pub fn is_configured(auth: &AuthConfig) -> bool {
    match auth.email_transport.as_str() {
        "log" => true,
        "smtp" => !auth.smtp_host.is_empty() && !auth.smtp_from.is_empty(),
        _ => false,
    }
}

/// 发送一封信。
///
/// # Errors
/// 传输未配置或 SMTP 对话失败。
pub async fn send(auth: &AuthConfig, mail: &Mail) -> Result<(), String> {
    match auth.email_transport.as_str() {
        "log" => {
            tracing::info!(
                email.to = %mail.to,
                email.subject = %mail.subject,
                email.body = %mail.body,
                "email captured by the log transport"
            );
            Ok(())
        }
        "smtp" if is_configured(auth) => {
            tokio::time::timeout(Duration::from_secs(10), send_smtp(auth, mail))
                .await
                .map_err(|_| "SMTP delivery timed out".to_owned())?
        }
        _ => Err("email delivery is not configured".to_owned()),
    }
}

async fn send_smtp(auth: &AuthConfig, mail: &Mail) -> Result<(), String> {
    let address = format!("{}:{}", auth.smtp_host, auth.smtp_port);
    let stream = TcpStream::connect(address.as_str())
        .await
        .map_err(|e| e.to_string())?;
    let (read, mut stream) = stream.into_split();
    let mut reader = BufReader::new(read);
    expect(&mut reader, &[220]).await?;
    command(
        &mut stream,
        &mut reader,
        &format!("EHLO {}", auth.smtp_host),
        &[250],
    )
    .await?;
    if !auth.smtp_username.expose().is_empty() {
        let raw = format!(
            "\0{}\0{}",
            auth.smtp_username.expose(),
            auth.smtp_password.expose()
        );
        let encoded = base64_encode(raw.as_bytes());
        command(
            &mut stream,
            &mut reader,
            &format!("AUTH PLAIN {encoded}"),
            &[235],
        )
        .await?;
    }
    command(
        &mut stream,
        &mut reader,
        &format!("MAIL FROM:<{}>", auth.smtp_from),
        &[250],
    )
    .await?;
    command(
        &mut stream,
        &mut reader,
        &format!("RCPT TO:<{}>", mail.to),
        &[250, 251],
    )
    .await?;
    command(&mut stream, &mut reader, "DATA", &[354]).await?;
    let payload = format!(
        "From: {}\r\nTo: {}\r\nSubject: {}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n.\r\n",
        auth.smtp_from, mail.to, mail.subject, mail.body
    );
    stream
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    expect(&mut reader, &[250]).await?;
    let _ = stream.write_all(b"QUIT\r\n").await;
    Ok(())
}

async fn command(
    stream: &mut OwnedWriteHalf,
    reader: &mut BufReader<OwnedReadHalf>,
    line: &str,
    ok: &[u16],
) -> Result<(), String> {
    stream
        .write_all(format!("{line}\r\n").as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    expect(reader, ok).await
}

async fn expect(reader: &mut BufReader<OwnedReadHalf>, ok: &[u16]) -> Result<(), String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("smtp connection closed".to_owned());
        }
        let code: u16 = line.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
        let more = line.as_bytes().get(3) == Some(&b'-');
        if !ok.contains(&code) {
            return Err(format!("smtp rejected the command: {}", line.trim()));
        }
        if !more {
            return Ok(());
        }
    }
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = (u32::from(data[i]) << 16) | (u32::from(data[i + 1]) << 8) | u32::from(data[i + 2]);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    if i < data.len() {
        let remain = data.len() - i;
        let mut n = u32::from(data[i]) << 16;
        if remain == 2 {
            n |= u32::from(data[i + 1]) << 8;
        }
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if remain == 2 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
            out.push('=');
        } else {
            out.push('=');
            out.push('=');
        }
    }
    out
}
