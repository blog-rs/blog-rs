//! 权限模型：按用户存储的十六进制位掩码。
//!
//! 每类资源（文章 `post`、评论 `comment`）分 `own` / `other` 两个范围，
//! 每个范围是一个十六进制掩码：
//!
//! | 位 | 值 | 含义 |
//! |---|---|---|
//! | read | `1` | 读取本人未发布文章；评论他人文章 / 回复他人评论的前置条件 |
//! | create | `2` | 新增 |
//! | update | `4` | 修改（发布、归档、定时也归入修改） |
//! | delete | `8` | 删除 |
//!
//! 例如 `{"post":{"own":"F","other":"1"},"comment":{"own":"F","other":"1"}}`
//! 表示：对自己的文章与评论拥有全部权限，对他人的只有只读。
//!
//! 管理员（`users.is_admin`）绕过全部内容位校验；后台能力不进入位掩码。

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// 可授权的资源类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resource {
    /// 文章。
    Post,
    /// 评论。
    Comment,
}

impl Resource {
    /// 与 JSON 键一致的名称。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Comment => "comment",
        }
    }
}

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 资源范围：自己的 / 他人的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// 自己创建的资源。
    Own,
    /// 他人的资源。
    Other,
}

impl Scope {
    /// 与 JSON 键一致的名称。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 对一个资源可以执行的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// 读取。
    Read,
    /// 新增。
    Create,
    /// 修改、发布、归档、定时。
    Update,
    /// 删除。
    Delete,
}

impl Action {
    /// 该动作对应的位。
    #[must_use]
    pub const fn bit(self) -> Mask {
        match self {
            Self::Read => Mask::READ,
            Self::Create => Mask::CREATE,
            Self::Update => Mask::UPDATE,
            Self::Delete => Mask::DELETE,
        }
    }

    /// 人类可读名称。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 四位权限掩码。JSON 里序列化为大写十六进制字符串。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub struct Mask(u8);

impl Mask {
    /// 无权限。
    pub const NONE: Self = Self(0);
    /// 读。
    pub const READ: Self = Self(1);
    /// 新增。
    pub const CREATE: Self = Self(2);
    /// 修改（含发布）。
    pub const UPDATE: Self = Self(4);
    /// 删除。
    pub const DELETE: Self = Self(8);
    /// 全部四位。
    pub const ALL: Self = Self(0xF);

    /// 由位值构造。`0..=F` 之外返回 `None`。
    #[must_use]
    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits & !0xF == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    /// 原始位值。
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// 是否包含 `required` 的全部位。
    #[must_use]
    pub const fn contains(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }

    /// 解析单个十六进制字符（大小写均可）。
    #[must_use]
    pub fn parse_hex(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        let mut chars = raw.chars();
        let digit = chars.next()?.to_digit(16)?;
        if chars.next().is_some() {
            return None;
        }
        u8::try_from(digit).ok().and_then(Self::from_bits)
    }

    /// 规范化后的十六进制字符串（大写、无前导零）。
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("{:X}", self.0)
    }
}

impl fmt::Display for Mask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Mask {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Mask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse_hex(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "permission mask must be one hex digit 0-9A-F, got {raw:?}"
            ))
        })
    }
}

/// 一类资源的 own/other 掩码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scoped {
    /// 自己创建的资源。
    #[serde(default)]
    pub own: Mask,
    /// 他人的资源。
    #[serde(default)]
    pub other: Mask,
}

impl Scoped {
    /// 取某一范围的掩码。
    #[must_use]
    pub const fn get(self, scope: Scope) -> Mask {
        match scope {
            Scope::Own => self.own,
            Scope::Other => self.other,
        }
    }
}

/// 一个用户的完整内容权限。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// 文章。
    #[serde(default)]
    pub post: Scoped,
    /// 评论。
    #[serde(default)]
    pub comment: Scoped,
}

impl Permissions {
    /// 只读：自己的与他人的都能读，但不能写。
    #[must_use]
    pub const fn read_only() -> Self {
        Self {
            post: Scoped {
                own: Mask::READ,
                other: Mask::READ,
            },
            comment: Scoped {
                own: Mask::READ,
                other: Mask::READ,
            },
        }
    }

    /// 全权限。管理员使用。
    #[must_use]
    pub const fn full() -> Self {
        Self {
            post: Scoped {
                own: Mask::ALL,
                other: Mask::ALL,
            },
            comment: Scoped {
                own: Mask::ALL,
                other: Mask::ALL,
            },
        }
    }

    /// 取某一类资源的范围权限。
    #[must_use]
    pub const fn resource(self, resource: Resource) -> Scoped {
        match resource {
            Resource::Post => self.post,
            Resource::Comment => self.comment,
        }
    }

    /// 是否允许。
    #[must_use]
    pub const fn allows(self, resource: Resource, scope: Scope, action: Action) -> bool {
        self.resource(resource).get(scope).contains(action.bit())
    }
}

/// 拒绝原因。会写进日志与 403 的原因字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyReason {
    /// 需要内置管理员。
    AdminRequired,
    /// 缺少某个资源范围上的动作位。
    Missing {
        /// 资源。
        resource: Resource,
        /// 范围。
        scope: Scope,
        /// 动作。
        action: Action,
    },
}

impl fmt::Display for DenyReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AdminRequired => f.write_str("administrator privileges required"),
            Self::Missing {
                resource,
                scope,
                action,
            } => write!(f, "missing {action} on {resource}:{scope}"),
        }
    }
}

/// 判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// 允许。
    Allow,
    /// 拒绝。
    Deny(DenyReason),
}

impl Decision {
    /// 是否允许。
    #[must_use]
    pub const fn is_allow(&self) -> bool {
        matches!(self, Self::Allow)
    }

    /// 是否拒绝。
    #[must_use]
    pub const fn is_deny(&self) -> bool {
        matches!(self, Self::Deny(_))
    }

    /// 拒绝原因（允许时为 `None`）。
    #[must_use]
    pub const fn reason(&self) -> Option<&DenyReason> {
        match self {
            Self::Allow => None,
            Self::Deny(reason) => Some(reason),
        }
    }
}

/// 一次判定所依据的主体。
#[derive(Debug, Clone)]
pub struct Principal {
    /// 用户 id。
    pub user_id: Uuid,
    /// 是否内置管理员。
    pub is_admin: bool,
    /// 内容权限。
    pub permissions: Permissions,
}

impl Principal {
    /// 构造。
    #[must_use]
    pub const fn new(user_id: Uuid, is_admin: bool, permissions: Permissions) -> Self {
        Self {
            user_id,
            is_admin,
            permissions,
        }
    }

    /// 资源归属对应的范围。
    #[must_use]
    pub fn scope_for(&self, owner_id: Uuid) -> Scope {
        if owner_id == self.user_id {
            Scope::Own
        } else {
            Scope::Other
        }
    }

    /// 对某个具体资源的动作判定。管理员直接允许。
    #[must_use]
    pub fn can(&self, resource: Resource, action: Action, owner_id: Uuid) -> Decision {
        if self.is_admin {
            return Decision::Allow;
        }
        let scope = self.scope_for(owner_id);
        if self.permissions.allows(resource, scope, action) {
            Decision::Allow
        } else {
            Decision::Deny(DenyReason::Missing {
                resource,
                scope,
                action,
            })
        }
    }

    /// 新增资源（资源创建后即归自己）。
    #[must_use]
    pub fn can_create(&self, resource: Resource) -> Decision {
        if self.is_admin
            || self
                .permissions
                .allows(resource, Scope::Own, Action::Create)
        {
            Decision::Allow
        } else {
            Decision::Deny(DenyReason::Missing {
                resource,
                scope: Scope::Own,
                action: Action::Create,
            })
        }
    }

    /// 查看非公开内容（草稿、待审）。公开内容不需要权限。
    #[must_use]
    pub fn can_view_non_public(&self, resource: Resource, owner_id: Uuid) -> bool {
        self.can_view_non_public_scope(resource, self.scope_for(owner_id))
    }

    /// 列表和详情共用可见性规则。普通读权限不包含他人未发布的文章。
    #[must_use]
    pub fn can_view_non_public_scope(&self, resource: Resource, scope: Scope) -> bool {
        let action = match (resource, scope) {
            (Resource::Post, Scope::Other) => Action::Update,
            _ => Action::Read,
        };
        self.is_admin || self.permissions.allows(resource, scope, action)
    }

    /// 创建评论：需要 `comment.own.create`；评论他人文章或回复他人评论时，
    /// 额外需要对应资源 `other.read`。
    #[must_use]
    pub fn can_create_comment(
        &self,
        article_owner: Uuid,
        parent_comment_owner: Option<Uuid>,
    ) -> Decision {
        if self.is_admin {
            return Decision::Allow;
        }
        if !self
            .permissions
            .allows(Resource::Comment, Scope::Own, Action::Create)
        {
            return Decision::Deny(DenyReason::Missing {
                resource: Resource::Comment,
                scope: Scope::Own,
                action: Action::Create,
            });
        }
        if article_owner != self.user_id
            && !self
                .permissions
                .allows(Resource::Post, Scope::Other, Action::Read)
        {
            return Decision::Deny(DenyReason::Missing {
                resource: Resource::Post,
                scope: Scope::Other,
                action: Action::Read,
            });
        }
        if let Some(owner) = parent_comment_owner
            && owner != self.user_id
            && !self
                .permissions
                .allows(Resource::Comment, Scope::Other, Action::Read)
        {
            return Decision::Deny(DenyReason::Missing {
                resource: Resource::Comment,
                scope: Scope::Other,
                action: Action::Read,
            });
        }
        Decision::Allow
    }
}

#[cfg(test)]
mod tests;
