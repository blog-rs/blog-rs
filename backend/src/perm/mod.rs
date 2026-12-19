//! 权限模型。
//!
//! 本模块是纯逻辑：按用户 JSONB 中的十六进制掩码判定 own/other 范围，
//! 不碰数据库、不碰 HTTP。内置管理员（`users.is_admin`）在判定层直接放行。

pub mod permission;

pub use permission::{
    Action, Decision, DenyReason, Mask, Permissions, Principal, Resource, Scope, Scoped,
};
