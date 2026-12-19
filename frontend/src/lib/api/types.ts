/**
 * 后端 API 的领域类型。
 *
 * 结构化的 OpenAPI 契约直接使用生成的类型，文档中仍为开放 JSON
 * 的业务响应在这里声明前端实际读取的字段。
 */

import type {components} from './schema.gen';

/** RFC 9457 problem+json 里 422 的字段级错误。 */
export type FieldError = components['schemas']['FieldError'];

/** 后端所有错误的统一形状（RFC 9457）。 */
export type ProblemDetails = components['schemas']['ProblemDetails'] & {
  /** 503 时后端会带上依赖探测结果。 */
  dependencies?: Record<string, string>;
  /** 仅 `account-banned`：解封时间（缺省表示永久）。 */
  banned_until?: string;
  /** 仅 `account-banned`：封禁原因。 */
  ban_reason?: string;
};

/** 成功响应信封：`meta` 永远存在。 */
export interface Envelope<T> {
  data: T;
  meta: Record<string, unknown>;
}

/** 游标分页的 meta。 */
export interface PageMeta {
  page_size: number;
  next_cursor: string | null;
  has_more: boolean;
}

/** 响应里同时带上局部时间与所用时区（API.md §1.7）。 */
export interface LocalisedTime {
  timezone?: string | null;
  created_at?: string | null;
  created_at_local?: string | null;
  updated_at?: string | null;
  updated_at_local?: string | null;
  published_at?: string | null;
  published_at_local?: string | null;
  publish_at?: string | null;
  publish_at_local?: string | null;
}

export interface AuthorRef {
  id: string;
  username: string;
  display_name?: string | null;
  avatar_url?: string | null;
}

export interface CategoryRef {
  id: string;
  slug: string;
  name: string;
}

/** 文章状态机：draft → scheduled → published ⇄ archived */
export type ArticleStatus =
  'draft' | 'pending' | 'scheduled' | 'published' | 'archived';

/** 评论审核继承策略。 */
export type CommentApproval = 'inherit' | 'required' | 'not_required';

export interface ArticleSummary extends LocalisedTime {
  id: string;
  slug: string;
  title: string;
  summary: string | null;
  locale: 'zh-CN' | 'en';
  status: ArticleStatus;
  category: CategoryRef | null;
  author: AuthorRef | null;
  view_count: number;
  reading_minutes: number;
  allow_comment: boolean;
  require_comment_approval: CommentApproval;
  created_at: string | null;
  updated_at: string | null;
}

export interface Article extends ArticleSummary {
  content_md: string;
  /** Returned by article detail for the current caller. */
  can_edit?: boolean;
}

export interface Page extends LocalisedTime {
  id: string;
  slug: string;
  title: string;
  content_md: string;
  status: 'draft' | 'published';
  author: AuthorRef | null;
  created_at: string | null;
  updated_at: string | null;
}

export interface Category {
  id: string;
  slug: string;
  name: string;
  description: string | null;
  owner: AuthorRef | null;
  parent_id: string | null;
  article_count: number;
  created_at: string | null;
  updated_at: string | null;
}

export type CommentStatus = 'visible' | 'pending' | 'rejected';

export interface Comment {
  id: string;
  article_id: string;
  parent_id: string | null;
  depth: number;
  content_md: string;
  status: CommentStatus;
  author: AuthorRef | null;
  created_at: string | null;
  created_at_local?: string | null;
  timezone?: string | null;
}

/** 用户组标签（纯展示，不参与授权判定）。 */
export type GroupKey =
  | 'root'
  | 'superadmin'
  | 'admin'
  | 'author'
  | 'member'
  | 'reader'
  | (string & {});

export interface Group {
  key: GroupKey;
  name: string;
  description: string;
  is_system: boolean;
}

export interface TwoFactorState {
  totp_enabled: boolean;
  email_enabled: boolean;
}

/** own / other 两个范围的十六进制权限掩码（单个字符 0-9A-F）。 */
export interface ScopedMask {
  own: string;
  other: string;
}

/** 内容权限矩阵：文章与评论各分 own / other。 */
export interface PermissionMatrix {
  post: ScopedMask;
  comment: ScopedMask;
}

/** 解析十六进制掩码为位值（无效返回 0）。 */
export function maskBits(mask: string | undefined): number {
  const digit = Number.parseInt((mask ?? '0').trim(), 16);
  return Number.isFinite(digit) && digit >= 0 && digit <= 15 ? digit : 0;
}

/** 位定义：1 读、2 增、4 改（含发布）、8 删。 */
export const MASK_READ = 0x1;
export const MASK_CREATE = 0x2;
export const MASK_UPDATE = 0x4;
export const MASK_DELETE = 0x8;

/** 当前生效的封禁记录。 */
export interface BanInfo {
  id: string;
  reason: string | null;
  banned_at: string;
  banned_until: string | null;
}

export interface User extends LocalisedTime {
  id: string;
  username: string;
  email: string;
  display_name: string | null;
  avatar_url: string | null;
  bio: string | null;
  group: GroupKey;
  is_admin: boolean;
  status: 'active' | 'banned' | (string & {});
  /** 当前生效的封禁；未封禁时为 null/undefined。 */
  ban?: BanInfo | null;
  two_factor?: TwoFactorState;
  email_verified_at?: string | null;
  last_login_at?: string | null;
  last_login_at_local?: string | null;
  /** GET /users/me 返回的内容权限矩阵。 */
  permissions?: PermissionMatrix;
}

export type AlertSeverity = 'critical' | 'warning' | 'info';

export interface Alert {
  id: number;
  severity: AlertSeverity;
  kind: string;
  subject: string;
  message: string;
  details: Record<string, unknown> | null;
  created_at: string;
  created_at_local?: string | null;
  acknowledged_at: string | null;
  acknowledged_at_local?: string | null;
  acknowledged_by: string | null;
}

export interface AuditLog {
  id: string | number;
  actor_id: string | null;
  action: string;
  target_type: string | null;
  target_id: string | null;
  before: unknown;
  after: unknown;
  ip: string | null;
  request_id: string | null;
  created_at: string;
  created_at_local?: string | null;
}

export interface MediaItem {
  id: string;
  url: string;
  filename?: string;
  mime: string;
  size_bytes: number;
  width: number;
  height: number;
  uploaded_by?: string | null;
  created_at?: string | null;
}

/** 站点设置：白名单键 → 值。 */
export type SiteSettings = Record<string, string | number | boolean>;

/** 公开子集：公共站点能看到的站点信息。 */
export interface PublicSiteInfo {
  title: string;
  description: string;
  baseUrl: string;
  timezone: string;
  defaultPageSize: number;
  maxPageSize: number;
  moderationEnabled: boolean;
}

/** 登录接口的三种结果（API.md §5）。 */
export type LoginResult =
  | {status: 'authenticated'; user: AuthorRef; csrf_token: string}
  | {status: '2fa_required'; challenge_id: string; methods: string[]}
  | {status: '2fa_enrollment_required'; user: {id: string}};

export type SetupStatus =
  components['schemas']['ApiResponse_SetupStatusData']['data'];

/** 通用列表查询参数（游标分页，见 API.md §1.5）。 */
export interface ListQuery {
  page_size?: number;
  cursor?: string | null;
  sort?: string;
  status?: string;
  category_id?: string;
  author_id?: string;
  q?: string;
}

export interface TwoFactorSetup {
  secret: string;
  otpauth_uri: string;
  issuer: string;
  account: string;
}
