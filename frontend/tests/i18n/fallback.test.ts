/**
 * §7 用例 4（不可跳过）：**i18n 缺 key 时回退到默认语言，且开发模式有告警**。
 *
 * 附带：中英文语言包 key 集合必须完全一致（缺一个就说明有漏翻）。
 */
import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';

import {
  DEFAULT_LOCALE,
  LOCALES,
  clearMissingKeys,
  createTranslator,
  getMissingKeys,
  keysOf,
} from '@/i18n';
import {lookupWithFallback} from '@/i18n/resolve';
import {formatTimeField} from '@/lib/datetime';

beforeEach(() => {
  clearMissingKeys();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('i18n 缺 key 回退', () => {
  it('请求语言缺 key 时回退到默认语言，并标记发生了回退', () => {
    // 用合成字典精确构造「en 漏翻、zh-CN 有」的场景。
    const dicts = {
      'zh-CN': {'common.nav.home': '首页'},
      en: {},
    };

    const result = lookupWithFallback(
      dicts,
      'common.nav.home',
      'en',
      DEFAULT_LOCALE,
    );
    expect(result.value).toBe('首页');
    expect(result.resolvedLocale).toBe('zh-CN');
    expect(result.fellBack).toBe(true);
    expect(result.missing).toBe(false);
  });

  it('请求语言命中的优先使用本语言，不触发回退', () => {
    const dicts = {
      'zh-CN': {'common.nav.home': '首页'},
      en: {'common.nav.home': 'Home'},
    };
    const result = lookupWithFallback(
      dicts,
      'common.nav.home',
      'en',
      DEFAULT_LOCALE,
    );
    expect(result.value).toBe('Home');
    expect(result.fellBack).toBe(false);
  });

  it('两个语言都缺时标记 missing', () => {
    const result = lookupWithFallback(
      {'zh-CN': {}, en: {}},
      'nope',
      'en',
      DEFAULT_LOCALE,
    );
    expect(result.value).toBeNull();
    expect(result.missing).toBe(true);
  });

  it('t() 在两个语言都缺 key 时回显 key 本身，并在开发模式告警', () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});

    const result = createTranslator('en').t('this.key.does.not.exist');

    expect(result).toBe('this.key.does.not.exist');
    expect(warn).toHaveBeenCalled();
    const missing = getMissingKeys();
    expect(missing.some(item => item.key === 'this.key.does.not.exist')).toBe(
      true,
    );
  });

  it('缺 key 记录里包含语言与次数，便于定位漏翻', () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    createTranslator('en').t('missing.key.one');
    createTranslator('en').t('missing.key.one');

    const entry = getMissingKeys().find(item => item.key === 'missing.key.one');
    expect(entry?.locale).toBe('en');
    expect(entry?.count).toBe(2);
  });

  it('占位符插值正确，且未知占位符原样保留', () => {
    const {t} = createTranslator('zh-CN');
    expect(t('common.units.minutesRead', {count: 5})).toContain('5');
    // 未提供参数时保留占位符，便于一眼看出漏传
    expect(t('common.units.minutesRead')).toContain('{count}');
  });

  it('正确语言不触发告警', () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    createTranslator('zh-CN').t('common.nav.home');
    createTranslator('en').t('common.nav.articles');
    expect(warn).not.toHaveBeenCalled();
    expect(getMissingKeys()).toHaveLength(0);
  });
});

describe('语言包完整性', () => {
  it('zh-CN 与 en 的 key 集合完全一致（无漏翻）', () => {
    const zh = keysOf('zh-CN');
    const en = keysOf('en');

    const missingInEn = zh.filter(key => !en.includes(key));
    const missingInZh = en.filter(key => !zh.includes(key));

    expect(missingInEn, `en 缺少：${missingInEn.join(', ')}`).toEqual([]);
    expect(missingInZh, `zh-CN 缺少：${missingInZh.join(', ')}`).toEqual([]);
  });

  it('四种命名空间都有内容', () => {
    for (const locale of LOCALES) {
      const keys = keysOf(locale);
      expect(keys.some(key => key.startsWith('common.'))).toBe(true);
      expect(keys.some(key => key.startsWith('blog.'))).toBe(true);
      expect(keys.some(key => key.startsWith('admin.'))).toBe(true);
      expect(keys.some(key => key.startsWith('errors.'))).toBe(true);
    }
  });

  it('默认语言是 zh-CN', () => {
    expect(DEFAULT_LOCALE).toBe('zh-CN');
  });

  it('错误文案里不出现后端英文 detail 的痕迹', () => {
    // 后端 detail 是英文完整句；我们的文案不应包含这些话术
    const {t} = createTranslator('zh-CN');
    const forbidden = t('errors.forbidden');
    expect(forbidden).not.toContain('You are not allowed');
    expect(formatTimeField({}, 'published_at', 'zh-CN')).toBeNull();
  });
});
