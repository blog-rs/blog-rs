import {type Locale, localePath} from '@/i18n/locales';

/** Only destinations that the confirmation page can safely link to. */
export function outboundDestination(value: string, base?: URL): URL | null {
  try {
    const url = new URL(value, base);
    if (url.username || url.password) {
      return null;
    }
    if (['http:', 'https:', 'mailto:'].includes(url.protocol)) {
      return url;
    }
  } catch {
    // A malformed destination stays unclickable.
  }
  return null;
}

export function linkPolicy(
  siteUrl: string,
  hosts: string,
  locale: Locale,
  confirmationPath?: (destination: string) => string,
) {
  const site = outboundDestination(siteUrl) ?? new URL('https://blog.invalid');
  const trusted = new Set(
    hosts
      .split(',')
      .map(host => host.trim().toLowerCase())
      .filter(Boolean),
  );

  return (
    href: string,
  ): {href: string; external: boolean; confirmation: boolean} | null => {
    const url = outboundDestination(href, site);
    if (!url) {
      return null;
    }
    if (url.origin === site.origin) {
      return {href, external: false, confirmation: false};
    }
    if (trusted.has(url.hostname)) {
      return {href: url.href, external: true, confirmation: false};
    }
    if (confirmationPath) {
      return {
        href: confirmationPath(url.href),
        external: true,
        confirmation: true,
      };
    }
    const query = new URLSearchParams({url: url.href});
    return {
      href: `${localePath('/out', locale)}?${query}`,
      external: true,
      confirmation: true,
    };
  };
}
