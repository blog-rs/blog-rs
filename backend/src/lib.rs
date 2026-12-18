//! 个人博客后端 —— 库入口。
//!
//! 二进制入口见 [`main.rs`](../src/main.rs)；本 crate 同时以 lib 形式暴露，
//! 供 `tests/` 下的集成测试直接复用装配逻辑。

#![forbid(unsafe_code)]
// 单元测试允许 unwrap/expect/panic：测试代码断言失败就应该直接 panic。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
#![warn(missing_docs)]

pub mod api;
pub mod auth;
pub mod config;
pub mod deps;
pub mod eol;
pub mod error;
pub mod kv;
pub mod perm;
pub mod repo;
pub mod service;
pub mod telemetry;

/// 进程退出码约定（写进 README，§6.2 / §11）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExitCode {
    /// 正常退出。
    Ok = 0,
    /// 配置错误（含非法组合，如 local 存储 + 多实例）。
    ConfigError = 2,
    /// `--safe-mode` 下 EOL / 未知版本 / EOL API 不可达导致拒绝启动。
    EolRejected = 3,
    /// 依赖（PostgreSQL / Valkey）不可达。
    DependencyUnavailable = 4,
}

impl ExitCode {
    /// 取整数退出码。
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}
