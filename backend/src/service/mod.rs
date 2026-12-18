//! 服务层：用例编排、事务边界、审计写入、越权校验。
//!
//! 分层约定：
//! * `repo` 只懂 SQL，`domain` 只懂业务数据，`api` 只懂 HTTP；
//! * **事务边界与权限判定在这里**，handler 不允许直接开事务。

pub mod articles;
pub mod auth;
