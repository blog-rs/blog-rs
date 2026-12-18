import {describe, expect, it} from 'vitest';

import {tocHeadings} from '@/lib/markdown/toc';

describe('目录条目', () => {
  it('只保留二级和三级标题', () => {
    expect(
      tocHeadings([
        {depth: 1, id: 'title', text: '标题'},
        {depth: 2, id: 'one', text: '第一节'},
        {depth: 3, id: 'one-a', text: '小节'},
        {depth: 4, id: 'detail', text: '细节'},
      ]).map(heading => heading.id),
    ).toEqual(['one', 'one-a']);
  });

  it('没有二三级标题时目录为空', () => {
    expect(tocHeadings([{depth: 1, id: 'title', text: '标题'}])).toEqual([]);
  });
});
