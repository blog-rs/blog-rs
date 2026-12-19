//! 生成 `openapi.json`。
//!
//! 用法：
//! ```sh
//! cargo run --example dump-openapi          # 写入 ./openapi.json
//! cargo run --example dump-openapi -- -      # 输出到 stdout
//! ```
//!
//! **不要手工编辑 `openapi.json`**：它由 `crate::api::router::openapi_router()` 生成，
//! 而后者同时用于注册真实路由，两者必然一致。修改接口请改 handler 上的 `#[utoipa::path]`。

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let document = blog_backend::api::router::openapi_router().into_openapi();
    let rendered = document.to_pretty_json()?;

    if std::env::args().nth(1).as_deref() == Some("-") {
        print!("{rendered}");
    } else {
        std::fs::write("openapi.json", &rendered)?;
        eprintln!("wrote openapi.json ({} bytes)", rendered.len());
    }

    Ok(())
}
