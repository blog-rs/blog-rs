/** 服务端响应类型来自生成的 OpenAPI 契约。 */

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
export type PageMeta = components['schemas']['PageMeta'];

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

export type AuthorRef = components['schemas']['AuthorRef'];
export type CategoryRef = components['schemas']['CategoryRef'];
export type ArticleStatus = components['schemas']['ArticleState'];
export type CommentApproval = components['schemas']['CommentApproval'];
export type ArticleSummary = components['schemas']['ArticleSummary'];
export type Article = components['schemas']['ArticleDetail'];
export type Page = components['schemas']['PageData'];
export type Category = components['schemas']['CategoryData'];
export type CommentStatus = components['schemas']['CommentState'];
export type Comment = components['schemas']['CommentData'];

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

export type TwoFactorState = components['schemas']['TwoFactorState'];

/** own / other 两个范围的十六进制权限掩码（单个字符 0-9A-F）。 */
export type ScopedMask = components['schemas']['ScopedMask'];

/** 内容权限矩阵：文章与评论各分 own / other。 */
export type PermissionMatrix = components['schemas']['PermissionMatrix'];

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
export type BanInfo = components['schemas']['BanInfo'];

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

export type MediaItem = components['schemas']['MediaData'] & {
  /** Optional filename supplied by older uploads. */
  filename?: string;
};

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

export type TwoFactorSetup = components['schemas']['TotpEnrollment'];
