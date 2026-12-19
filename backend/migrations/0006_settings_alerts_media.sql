-- 0006: 站点设置、告警、媒体

-- ---------------------------------------------------------------------------
-- 站点设置：白名单键 + JSONB 值
-- 键是**白名单**（CHECK 约束），未知键在数据库层就被拒绝，与 API 层的校验双保险。
-- ---------------------------------------------------------------------------
CREATE TABLE site_settings (
    key        text PRIMARY KEY,
    value      jsonb NOT NULL,
    updated_by uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT site_settings_key_whitelist CHECK (key IN (
        'site.title',
        'site.description',
        'site.base_url',
        'site.default_timezone',
        'registration.enabled',
        'registration.default_group',
        'registration.require_email_verification',
        'comment.moderation_enabled',
        'content.default_page_size',
        'content.max_page_size',
        'csp.extra_directives',
        -- 只读键：由配置文件/环境变量决定，API 只能读取不能修改（DESIGN §7 安全边界）
        'eol.safe_mode_strict'
    ))
);

COMMENT ON TABLE site_settings IS '站点设置；键为白名单。eol.safe_mode_strict 是只读键，API 不得修改';

INSERT INTO site_settings (key, value) VALUES
    ('site.title',                          '"My Blog"'),
    ('site.description',                    '""'),
    ('site.base_url',                       '"http://127.0.0.1:8080"'),
    ('site.default_timezone',               '"UTC"'),
    ('registration.enabled',                'false'),
    ('registration.default_group',          '"reader"'),
    ('registration.require_email_verification', 'false'),
    ('comment.moderation_enabled',          'false'),
    ('content.default_page_size',           '20'),
    ('content.max_page_size',               '100'),
    ('csp.extra_directives',                '""'),
    ('eol.safe_mode_strict',                '{"postgresql": false, "valkey": false}');

-- ---------------------------------------------------------------------------
-- 告警：EOL 等需要管理员在后台看到的提示。只追加 + 只可 ack，无删除接口。
-- ---------------------------------------------------------------------------
CREATE TABLE alerts (
    id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    severity        text NOT NULL,
    kind            text NOT NULL,
    subject         text NOT NULL,
    message         text NOT NULL,
    details         jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at      timestamptz NOT NULL DEFAULT now(),
    acknowledged_at timestamptz,
    acknowledged_by uuid REFERENCES users (id) ON DELETE SET NULL,

    CONSTRAINT alerts_severity CHECK (severity IN ('warning', 'critical')),
    CONSTRAINT alerts_kind     CHECK (kind IN ('eol', 'dependency', 'security')),
    CONSTRAINT alerts_subject_len CHECK (length(subject) BETWEEN 1 AND 200),
    CONSTRAINT alerts_message_len CHECK (length(message) BETWEEN 1 AND 1000),
    CONSTRAINT alerts_ack_consistency CHECK (
        (acknowledged_at IS NULL AND acknowledged_by IS NULL)
        OR acknowledged_at IS NOT NULL
    )
);

CREATE INDEX alerts_open_idx ON alerts (created_at DESC) WHERE acknowledged_at IS NULL;
CREATE INDEX alerts_kind_idx ON alerts (kind, created_at DESC);

-- ---------------------------------------------------------------------------
-- 媒体：上传记录。文件本身在本地磁盘或 S3 兼容对象存储。
-- ---------------------------------------------------------------------------
CREATE TABLE media (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id        uuid NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    storage_backend text NOT NULL,
    -- 服务端生成的存储键，绝不用用户输入拼路径（消除路径穿越）
    object_key      text NOT NULL UNIQUE,
    -- 内容哈希：用于秒传去重与完整性校验
    sha256          bytea NOT NULL,
    -- 重编码之后的真实类型，不是客户端声明的
    mime            text NOT NULL,
    size_bytes      integer NOT NULL,
    width           integer NOT NULL,
    height          integer NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    deleted_at      timestamptz,

    CONSTRAINT media_backend CHECK (storage_backend IN ('local', 's3')),
    -- 规格书 §10.6：图片上限 2 MiB
    CONSTRAINT media_size_limit CHECK (size_bytes > 0 AND size_bytes <= 2097152),
    CONSTRAINT media_mime_whitelist CHECK (mime IN (
        'image/jpeg', 'image/png', 'image/webp', 'image/gif', 'image/avif'
    )),
    CONSTRAINT media_dimensions CHECK (width > 0 AND height > 0),
    -- 解压炸弹防护：与应用的像素上限保持一致
    CONSTRAINT media_pixels CHECK (width::bigint * height::bigint <= 50000000),
    CONSTRAINT media_sha256_len CHECK (octet_length(sha256) = 32)
);

CREATE INDEX media_owner_idx ON media (owner_id, created_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX media_sha256_idx ON media (sha256) WHERE deleted_at IS NULL;
