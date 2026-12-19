/**
 * 文章与独立页面共用的目录条目。
 *
 * 只收二级和三级：一级通常是页面标题，四级及以下放进目录会把侧栏拉得很长。
 */

export interface TocHeading {
  depth: number;
  id: string;
  text: string;
}

export function tocHeadings(headings: readonly TocHeading[]): TocHeading[] {
  return headings.filter(heading => heading.depth === 2 || heading.depth === 3);
}
