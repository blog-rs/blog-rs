import {describe, expect, it} from 'vitest';
import {linkPolicy, outboundDestination} from '@/lib/site/outbound-links';

describe('outbound links', () => {
  it('allows internal links and exact trusted hostnames', () => {
    const link = linkPolicy(
      'https://blog.example.com',
      'doc.rust-lang.org',
      'zh-CN',
    );
    for (const href of [
      '#heading',
      '/articles/demo',
      'https://blog.example.com/archive',
      'https://doc.rust-lang.org/',
    ]) {
      expect(link(href)?.confirmation).toBe(false);
    }
    expect(link('https://doc.rust-lang.org.example.com/')?.confirmation).toBe(
      true,
    );
  });

  it('preserves the complete destination and routes English to its confirmation page', () => {
    const href = 'https://example.com/article?q=rust&x=1#section';
    const link = linkPolicy('https://blog.example.com', '', 'en')(href);
    const page = new URL(link!.href, 'https://blog.example.com');
    expect(page.pathname).toBe('/en/out');
    expect(page.searchParams.get('url')).toBe(href);
  });

  it('does not make unsupported or misleading destinations clickable', () => {
    for (const href of [
      'javascript:example',
      'data:text/html,example',
      'https://trusted.example@other.example/',
    ]) {
      expect(outboundDestination(href)).toBeNull();
    }
  });
});
