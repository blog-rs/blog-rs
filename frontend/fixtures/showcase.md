# 公式、图表和代码高亮

这篇笔记用来检阅 Markdown 扩展：GFM 表格、LaTeX、Mermaid，以及按语言上色的代码块。颜色写在外部样式表里，页面本身没有内联样式。

## 表格和任务

| 能力 | 写法 | 产物 |
| --- | --- | --- |
| 表格 | GFM | HTML table |
| 公式 | LaTeX | MathML |
| 图表 | mermaid 围栏 | SVG |
| 高亮 | 围栏上的语言名 | 带 class 的代码 |

- [x] 表格、删除线、任务列表
- [x] 行内公式和行间公式
- [ ] 换成你自己的图

旧的做法是 ~~先渲染再信任~~。现在是先清洗，再排版。

## 公式

质能方程 $E = mc^2$。高斯积分单独占一行：

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

柯西积分公式：

$$
\frac{1}{2\pi i}\oint_C \frac{f(z)}{z-a}\,dz = f(a)
$$

## 图表

```mermaid
flowchart LR
  MD[Markdown 原文] --> Clean[白名单清洗]
  Clean --> Math[MathML]
  Clean --> Diagram[Mermaid SVG]
  Clean --> Code[Shiki 高亮]
  Math --> Page[静态页面]
  Diagram --> Page
  Code --> Page
```

## 代码

```rust
fn energy(mass: f64) -> f64 {
    const C: f64 = 299_792_458.0;
    mass * C * C
}
```

```ts
export function readingMinutes(markdown: string): number {
  const words = markdown.trim().split(/\s+/).length;
  return Math.max(1, Math.ceil(words / 220));
}
```

```sql
SELECT slug, title
FROM articles
WHERE status = 'published'
ORDER BY published_at DESC
LIMIT 20;
```

> 代码窗口右上角的「复制」拿到的是源码，不是带颜色的 HTML。
