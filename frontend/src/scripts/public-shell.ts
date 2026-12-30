import {
  type Locale,
  createTranslator,
  localeFromPath,
  localePath,
} from '@/i18n';
import {ContentError, fetchSiteInfo} from '@/lib/content/public-client';
import {escapeHtml} from '@/lib/markdown/preview';
import type {PublicSiteInfo} from '@/lib/api/types';

export const root = document.getElementById('app-root');
export const locale: Locale = localeFromPath(window.location.pathname);
export const {t} = createTranslator(locale);
export const HOME = localePath('/', locale);

let site: PublicSiteInfo | null = null;

export async function siteInfo(
  signal: AbortSignal,
  refresh = false,
): Promise<PublicSiteInfo> {
  if (refresh || !site) {
    const current = await fetchSiteInfo(signal);
    signal.throwIfAborted();
    site = current;
  }
  return site;
}

export function container(): HTMLElement {
  if (!root) {
    throw new Error('缺少 #app-root 容器');
  }
  return root;
}

const hero = () => document.querySelector<HTMLElement>('[data-app-hero]');
const heroCopy = () =>
  document.querySelector<HTMLElement>('[data-app-hero-copy]');
export const heroTitle = () =>
  document.querySelector<HTMLElement>('[data-app-title]');
const heroDescription = () =>
  document.querySelector<HTMLElement>('[data-app-description]');
const heroMeta = () => document.querySelector<HTMLElement>('[data-app-meta]');
const heroDown = () => document.querySelector<HTMLElement>('[data-app-down]');
const heroImage = () =>
  document.querySelector<HTMLElement>('[data-app-hero-image]');
const appMain = () => document.querySelector<HTMLElement>('[data-app-main]');

function setMetaTag(selector: string, content: string): void {
  const el = document.querySelector<HTMLMetaElement>(selector);
  if (el) {
    el.content = content;
  }
}

function setPageTitle(title: string, description?: string): void {
  const fullTitle = site?.title ? `${title} — ${site.title}` : title;
  document.title = fullTitle;
  setMetaTag('meta[property="og:title"]', fullTitle);
  setMetaTag('meta[name="twitter:title"]', fullTitle);
  if (description) {
    setMetaTag('meta[name="description"]', description);
    setMetaTag('meta[property="og:description"]', description);
    setMetaTag('meta[name="twitter:description"]', description);
  }
}

export function setBusy(busy: boolean): void {
  container().setAttribute('aria-busy', String(busy));
}

interface HeroInput {
  title: string;
  description?: string;
  metaHtml?: string;
  home?: boolean;
  compact?: boolean;
  article?: boolean;
}

export function setHero(input: HeroInput): void {
  const header = hero();
  const copy = heroCopy();
  const heading = heroTitle();
  if (header) {
    header.classList.toggle('butterfly-hero--home', Boolean(input.home));
    header.classList.toggle('butterfly-hero--compact', Boolean(input.compact));
  }
  const image = heroImage();
  if (image) {
    image.hidden = Boolean(input.compact);
  }
  if (copy) {
    copy.hidden = Boolean(input.compact);
  }
  if (heading) {
    heading.textContent = input.title;
    heading.setAttribute('lang', locale);
  }
  copy?.classList.toggle(
    'butterfly-hero__copy--article',
    Boolean(input.article),
  );

  setHeroDetails(input);
  setPageTitle(input.title, input.description ?? site?.description);
}

function setHeroDetails(input: HeroInput): void {
  const description = heroDescription();
  if (description) {
    description.textContent = input.description ?? '';
    description.hidden = !input.description;
  }
  const meta = heroMeta();
  if (meta) {
    meta.innerHTML = input.metaHtml ?? '';
    meta.hidden = !input.metaHtml;
  }
  const down = heroDown();
  if (down) {
    down.hidden = !input.home;
  }
}

interface LayoutInput {
  split?: boolean;
  padded?: boolean;
}

export function setLayout(input: LayoutInput): void {
  appMain()?.classList.toggle('butterfly-main--split', Boolean(input.split));
  container().classList.toggle('butterfly-panel', Boolean(input.padded));
  container().classList.toggle(
    'butterfly-content--padded',
    Boolean(input.padded),
  );
}

export function setAside(html: string | null): void {
  const existing = document.querySelector('.butterfly-aside');
  existing?.remove();
  if (!html) {
    return;
  }
  appMain()?.insertAdjacentHTML('beforeend', html);
}

export function updateCanonical(path: string, articleLanguage?: Locale): void {
  const link = document.querySelector<HTMLLinkElement>('link[rel="canonical"]');
  const base = root?.dataset['canonicalBase'] ?? location.origin;
  const canonicalUrl = new URL(
    localePath(path, articleLanguage ?? locale),
    base,
  ).href;
  if (link) {
    link.href = canonicalUrl;
  }
  setMetaTag('meta[property="og:url"]', canonicalUrl);
  setMetaTag(
    'meta[property="og:type"]',
    articleLanguage ? 'article' : 'website',
  );
  setMetaTag(
    'meta[name="robots"]',
    path === '/search' ? 'noindex, nofollow' : 'index, follow',
  );
  updateAlternates(path, base, articleLanguage);
}

function updateAlternates(
  path: string,
  base: string,
  articleLanguage?: Locale,
): void {
  for (const alternate of document.querySelectorAll<HTMLLinkElement>(
    'link[hreflang], link[data-hreflang]',
  )) {
    const marker = alternate.hreflang || alternate.dataset['hreflang'] || '';
    alternate.dataset['hreflang'] = marker;
    if (articleLanguage) {
      alternate.removeAttribute('hreflang');
      alternate.removeAttribute('rel');
    } else {
      alternate.rel = 'alternate';
      alternate.hreflang = marker;
      alternate.href = new URL(
        localePath(path, marker === 'en' ? 'en' : 'zh-CN'),
        base,
      ).href;
    }
  }
}

export function failure(error: unknown): string {
  const message =
    error instanceof ContentError
      ? error.message
      : error instanceof Error
        ? error.message
        : '未知错误';
  return `<div class="butterfly-panel butterfly-content--padded" role="alert">
      <h2 class="mt-0 text-2xl font-bold">内容加载失败</h2>
      <p class="text-fg-muted break-all">${escapeHtml(message)}</p>
      <p class="mt-3"><button type="button" class="btn" data-retry>重试</button></p>
    </div>`;
}

export async function viewNotFound(): Promise<void> {
  setHero({title: t('blog.pages.notFound'), compact: true});
  setLayout({split: false});
  setAside(null);
  container().innerHTML = `<section class="text-center">
    <p class="text-6xl font-bold">404</p>
    <h2 class="text-2xl font-bold">${escapeHtml(t('blog.pages.notFound'))}</h2>
    <p class="mt-6"><a class="btn" href="${escapeHtml(HOME)}">${escapeHtml(t('common.nav.home'))}</a></p>
  </section>`;
}
