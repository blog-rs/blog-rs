//! 配置加载与校验。
//!
//! [`Config::load`] 根据环境变量和内置默认值构建配置，随后调用 [`Config::validate`]。
//! 启动代码应用命令行开关（`--safe-mode` / `--dev`），并用 [`Config::redacted`] 生成脱敏日志。

mod environment;
mod ip_block;
mod load;
mod redacted;
mod secret;
mod validate;

pub use ip_block::{ANTHROPIC_CRAWLER_CIDRS, default_blocked_ips};
pub use secret::Secret;

#[cfg(test)]
mod tests;

use std::{fmt, net::SocketAddr, path::PathBuf};

use ipnet::IpNet;

/// 配置错误。对应退出码 2。
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// 环境变量/TOML 字段解析失败。
    #[error("invalid value for configuration key `{key}`: {reason}")]
    Invalid {
        /// 配置键（环境变量名或 TOML 路径）。
        key: String,
        /// 非法原因。
        reason: String,
    },
    /// 必填项缺失。
    #[error("missing required configuration `{0}`")]
    Missing(String),
    /// 读取 TOML 文件失败。
    #[error("failed to read configuration file `{path}`: {reason}")]
    FileRead {
        /// 文件路径。
        path: String,
        /// 失败原因。
        reason: String,
    },
    /// 组合校验失败（例如安全相关开关互相矛盾）。
    #[error("invalid configuration combination: {0}")]
    Combination(String),
}

type Result<T> = std::result::Result<T, ConfigError>;

/// 运行环境。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    /// 本地开发。
    Dev,
    /// 预发。
    Staging,
    /// 生产。
    Prod,
}

impl Environment {
    /// 是否为生产环境。
    #[must_use]
    pub const fn is_prod(self) -> bool {
        matches!(self, Self::Prod)
    }
}

impl fmt::Display for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dev => "dev",
            Self::Staging => "staging",
            Self::Prod => "prod",
        })
    }
}

/// 应用级配置。
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// 运行环境。
    pub env: Environment,
    /// 开发模式（放宽 Cookie 安全属性与浏览器来源校验；生产环境需显式放行）。
    pub dev_mode: bool,
    /// 是否在受控内网允许生产环境开启 dev 模式（默认 false，见 DESIGN §10.10.3）。
    pub allow_dev_mode_in_prod: bool,
    /// 是否处于 `--safe-mode`（由命令行注入，不来自环境变量）。
    pub safe_mode: bool,
}

/// HTTP 服务配置。
#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// SHA-256 digest of the optional build-only read credential.
    pub ci_token_sha256: Option<Secret>,
    /// Shared per-credential read budget for the entire backend cluster.
    pub ci_reads_per_minute: u32,
    /// 监听地址。
    pub bind: SocketAddr,
    /// 请求体大小上限（字节）。上传路由另行放宽。
    pub body_limit_bytes: usize,
    /// 单请求处理超时（秒）。
    pub request_timeout_secs: u64,
    /// 优雅停机最长等待（秒）。
    pub shutdown_timeout_secs: u64,
    /// 可信反向代理 CIDR 列表；只有来自这些地址的 `X-Forwarded-For` 才被采信。
    pub trusted_proxies: Vec<IpNet>,
    /// 是否信任 `X-Forwarded-For`（为空表示完全不信任）。
    pub trust_forwarded_headers: bool,
    /// 访问黑名单 IP/CIDR 列表（默认包含 Anthropic ClaudeBot 爬虫网段，可通过 `BLOG_BLOCKED_IPS` 追加）。
    pub blocked_ips: Vec<IpNet>,
}

/// 数据库配置。
#[derive(Debug, Clone)]
pub struct DatabaseConfig {
    /// 连接串（含密码，`Debug` 输出已脱敏）。
    pub url: Secret,
    /// 连接池上限。
    pub max_connections: u32,
    /// 连接池下限。
    pub min_connections: u32,
    /// 获取连接超时（秒）。
    pub acquire_timeout_secs: u64,
    /// 是否在启动时执行迁移（默认 false；推荐用独立迁移任务）。
    pub migrate_on_start: bool,
}

/// Valkey 配置。
#[derive(Debug, Clone)]
pub struct ValkeyConfig {
    /// 连接串（可能含密码，`Debug` 输出已脱敏）。
    pub url: Secret,
    /// 连接池/复用连接数。
    pub connections: u32,
    /// 建连与命令超时（毫秒）。
    pub timeout_ms: u64,
}

/// 可观测性配置。
#[derive(Debug, Clone, Copy)]
pub enum LogFormat {
    /// JSON 结构化输出（生产默认）。
    Json,
    /// 人类可读（开发默认）。
    Pretty,
}

/// 可观测性配置。
#[derive(Debug, Clone)]
pub struct TelemetryConfig {
    /// 日志格式。
    pub log_format: LogFormat,
    /// 日志级别过滤指令。
    pub log_filter: String,
    /// 独立的指标监听地址，默认不开启。
    pub metrics_bind: Option<SocketAddr>,
    /// 独立抓取端口的访问令牌，非回环监听必填。
    pub metrics_token: Option<Secret>,
    /// 仅允许生产模式下的回环监听显式启用匿名抓取。
    pub metrics_allow_unauthenticated: bool,
}

/// 认证配置。
#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// JWT 签名密钥。**绝不打印**，`Debug` 由 [`Secret`] 屏蔽。
    pub jwt_secret: Secret,
    /// JWT 签发者。
    pub jwt_issuer: String,
    /// JWT 受众。
    pub jwt_audience: String,
    /// access token 有效期（秒）。规格书要求 ≤ 900。
    pub access_ttl_secs: u64,
    /// refresh token 有效期（秒）。规格书要求 7–30 天。
    pub refresh_ttl_secs: u64,
    /// 密码哈希算法名。
    pub password_algorithm: String,
    /// `off` | `admins` | `all`。默认 `admins`：`is_admin` 账号必须登记 TOTP。
    pub two_factor_policy: String,
    /// `off` | `log` | `smtp`。开发默认 `log`，把信写进日志。
    pub email_transport: String,
    /// SMTP 主机。明文对话，适合本机 Mailpit。
    pub smtp_host: String,
    /// SMTP 端口。
    pub smtp_port: u16,
    /// SMTP 用户名。
    pub smtp_username: Secret,
    /// SMTP 密码。
    pub smtp_password: Secret,
    /// 发件人地址。
    pub smtp_from: String,
    /// 站点对外地址，用来拼验证链接。
    pub public_base_url: String,
    /// A deployment explicitly supplied BLOG_PUBLIC_BASE_URL. Keep generated
    /// links, feeds and browser origin checks on that same public origin.
    pub public_base_url_managed: bool,
    /// 认证 Cookie 是否带 `Secure` 属性。
    ///
    /// dev 模式下为 `false`（否则 `http://localhost` 根本收不到 Cookie）；
    /// 生产必须为 `true`。
    pub cookie_secure: bool,
}

/// 初始化引导配置。
#[derive(Debug, Clone)]
pub struct BootstrapConfig {
    /// bootstrap token 文件路径。
    pub token_file: PathBuf,
    /// token 轮转周期（秒），规格书要求 300。
    pub rotate_secs: u64,
    /// 是否把当前 token 打印到 stdout（可用 `BOOTSTRAP_LOG_TOKEN=false` 关闭）。
    pub log_token: bool,
}

/// EOL 校验配置。
#[derive(Debug, Clone)]
pub struct EolConfig {
    /// Optional internal Pushgateway origin. Only lifecycle checks are sent here.
    pub pushgateway_url: Option<String>,
    /// Optional bearer credential for an HTTPS Pushgateway proxy.
    pub pushgateway_token: Option<Secret>,
    /// Stable site key used to replace the previous lifecycle snapshot.
    pub monitoring_site: String,
    /// 是否允许 safe-mode 下使用未过期的本地缓存（规格书 §6.2 要求启动日志打印其取值）。
    pub allow_stale_cache: bool,
    /// 本地缓存目录。
    pub cache_dir: PathBuf,
    /// 连接超时（秒）。
    pub connect_timeout_secs: u64,
    /// 单次查询总超时（秒）。
    pub total_timeout_secs: u64,
    /// 最大重试次数。
    pub max_retries: u32,
    /// EOL 前多少天开始告警。
    pub alert_days_before: u32,
    /// 后台复查间隔（小时）。
    pub recheck_interval_hours: u64,
    /// 强制严格的产品列表（safe-mode 之外单独收紧，规格书 §6.2「可覆盖单个产品」）。
    pub strict_products: Vec<String>,
}

/// 部署形态配置（用于 LB/HA 相关校验，见 DESIGN §10.7）。
#[derive(Debug, Clone)]
pub struct HaConfig {
    /// 是否以多实例方式部署。
    pub multi_instance: bool,
    /// 媒体存储后端。
    pub storage_backend: StorageBackend,
}

/// 媒体存储后端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StorageBackend {
    /// 本地文件系统（仅单实例）。
    Local,
    /// S3 兼容对象存储。
    S3,
}

/// 完整配置。
#[derive(Debug, Clone)]
pub struct Config {
    /// 应用级配置。
    pub app: AppConfig,
    /// HTTP 配置。
    pub http: HttpConfig,
    /// 数据库配置。
    pub database: DatabaseConfig,
    /// Valkey 配置。
    pub valkey: ValkeyConfig,
    /// 可观测性配置。
    pub telemetry: TelemetryConfig,
    /// 认证配置。
    pub auth: AuthConfig,
    /// 初始化引导配置。
    pub bootstrap: BootstrapConfig,
    /// EOL 校验配置。
    pub eol: EolConfig,
    /// 部署形态配置。
    pub ha: HaConfig,
}

impl AuthConfig {
    /// Explicit, deployment-managed canonical origin. Local standalone servers
    /// may still configure the address through the site settings.
    #[must_use]
    pub fn site_origin(&self) -> Option<&str> {
        self.public_base_url_managed
            .then_some(self.public_base_url.trim_end_matches('/'))
    }
}

/// Public links are rooted at the site origin. No paths, credentials, query
/// strings or fragments can be interpreted as part of the authority.
pub(crate) fn valid_origin(raw: &str) -> bool {
    let Ok(uri) = raw.parse::<axum::http::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri.path() == "/"
        && uri.query().is_none()
        && !raw.contains(['@', '#'])
        && authority
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        && !matches!(authority.host(), "" | ".")
        && (authority.as_str() == authority.host() || authority.port_u16().is_some())
}
