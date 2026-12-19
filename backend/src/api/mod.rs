//! HTTP 层：路由、处理器、DTO 与中间件。
//!
//! 约束（规格书 §10）：业务逻辑不得写在这里；handler 只做「解析入参 → 调 service → 组装响应」。

pub mod cookies;
pub mod dto;
pub mod handlers;
mod idempotency;
pub mod image;
pub mod json;
pub mod middleware;
pub mod router;
pub mod state;
pub(crate) mod timezone;

pub use state::AppState;
