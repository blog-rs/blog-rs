//! Exercise both TCP sockets on a real Pingora process.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn get(addr: SocketAddr, path: &str, headers: &str) -> String {
    let mut conn = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(
        conn,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{headers}\r\n"
    )
    .unwrap();
    let mut data = String::new();
    conn.read_to_string(&mut data).unwrap();
    data
}

#[test]
fn observes_gateway_denials_only_on_the_private_socket() {
    let public = TcpListener::bind("127.0.0.1:0").unwrap();
    let private = TcpListener::bind("127.0.0.1:0").unwrap();
    let addresses = (public.local_addr().unwrap(), private.local_addr().unwrap());
    drop((public, private));
    let (public, private) = addresses;
    let mut gateway = Process(
        Command::new(env!("CARGO_BIN_EXE_blog-gateway"))
            .env_clear()
            .env("BLOG_GATEWAY_BIND", public.to_string())
            .env("BLOG_GATEWAY_METRICS_BIND", private.to_string())
            .env("BLOG_METRICS_TOKEN", "test-scrape")
            .env("BLOG_GATEWAY_RATE_LIMIT_PER_MIN", "2")
            .env("BLOG_GATEWAY_STATIC_ROOT", "tests")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..100 {
        if TcpStream::connect(private).is_ok() && TcpStream::connect(public).is_ok() {
            break;
        }
        assert!(gateway.0.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(20));
    }
    let valid = "Authorization: Bearer test-scrape\r\n";
    assert!(get(public, "/metrics", valid).starts_with("HTTP/1.1 404"));
    assert!(
        get(
            public,
            "/private-test-slug?q=secret",
            "X-Blog-CI-Token: invalid\r\n"
        )
        .starts_with("HTTP/1.1 403")
    );
    assert!(get(public, "/private-test-slug", "").starts_with("HTTP/1.1 429"));
    assert!(
        TcpStream::connect(private).is_ok(),
        "private scrape socket never opened"
    );
    assert!(get(private, "/metrics", "").starts_with("HTTP/1.1 401"));
    assert!(
        get(private, "/metrics", "Authorization: Bearer invalid\r\n").starts_with("HTTP/1.1 401")
    );
    assert!(get(private, "/api/v1/articles", valid).starts_with("HTTP/1.1 404"));
    let text = get(private, "/metrics", valid);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    for item in [
        "blog_gateway_requests_total",
        "blog_gateway_request_duration_seconds_bucket",
        "reason=\"ci_invalid\"",
        "reason=\"rate_limit\"",
        "status=\"429\"",
    ] {
        assert!(text.contains(item), "{item}: {text}");
    }
    for item in ["test-scrape", "private-test-slug", "secret", "127.0.0.1"] {
        assert!(!text.contains(item));
    }

    #[cfg(unix)]
    terminate_gracefully(&mut gateway.0);
}

#[cfg(unix)]
fn terminate_gracefully(child: &mut Child) {
    assert!(
        Command::new("kill")
            .arg("-TERM")
            .arg(child.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(
                status.success(),
                "gateway should drain on SIGTERM: {status}"
            );
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "gateway must exit before the container stop deadline"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
