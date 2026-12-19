/**
 * 阅读时长估算。
 *
 * 中英文混排的粗略算法：CJK 字符按 400 字/分钟，其余按 200 词/分钟。
 * 这不是精确指标，只用于给读者一个量级参考。
 */

const CJK_PATTERN =
  /[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\u3040-\u30ff\uac00-\ud7af]/g;

/** 估算阅读分钟数，最小为 1。 @param {string} markdown */
export function readingMinutes(markdown) {
  if (!markdown) {
    return 1;
  }

  // 去掉代码块，代码的阅读速度与正文不同，且会让估算虚高。
  const withoutCode = markdown
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`[^`]*`/g, ' ');

  const cjkCount = (withoutCode.match(CJK_PATTERN) ?? []).length;
  const latinText = withoutCode.replace(CJK_PATTERN, ' ');
  const wordCount = latinText
    .split(/\s+/)
    .filter(token => /[\p{L}\p{N}]/u.test(token)).length;

  const minutes = cjkCount / 400 + wordCount / 200;
  return Math.max(1, Math.round(minutes));
}
