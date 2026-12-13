# HackDesk on GPUI

A paragraph with **bold**, *italic*, ~~strike~~, `inline code`, and a [link](https://hackmd.io). Click a line to see its Markdown source; the other lines hide it.

## Lists

- First bullet item
- Second bullet item that is long enough to wrap onto a second line at the default editor width, so wrapping shows
  - Nested bullet
1. One
2. Two

## HackMD syntax

Marks: ==highlighted==, ++inserted++, H~2~O, <kbd>Ctrl</kbd> + <kbd>S</kbd>, a footnote[^1], and :tada: :smile:.
A spoiler: ||the butler did it||. A bare link: https://hackmd.io, then a break<br>here.

[^1]: The footnote's text.

:::info
A container, tinted by its name.
:::

:::warning
Its opener and closer show while the cursor is inside it.
:::

> [!TIP]
> An alert has a coloured edge and a title.

| Feature | Status | Notes |
| :------ | :----: | ----: |
| **Tables** | drawn | Click a cell to edit its source |
| `code` and [links](https://hackmd.io) | styled | ~~old~~ *new* |
| A long cell that wraps onto a second line inside its column when the table is narrow | ok | |

## 中文與 Emoji

這是一段中文，包含**粗體**與 `程式碼`，還有 emoji 🙂。

### Code

```js
const greet = (name) => `Hello, ${name}!`;
console.log(greet('world'));
```

### Diagram

```mermaid
graph LR
  A[打開筆記] --> B{有網路?}
  B -->|有| C[同步到 HackMD]
  B -->|沒有| D[存在本機]
```

### Math

$$
\int_0^1 x^2\,dx = \frac{1}{3}
$$

> A blockquote line.
> > A nested quote with *emphasis*.

#### Heading 4

Plain paragraph at the end.
