import { describe, expect, it } from 'vitest'
import { mermaidBlocksIn, parseMarkdown } from './markdown'

describe('mermaidBlocksIn', () => {
  const cases: ReadonlyArray<readonly [string, string]> = [
    ['prose mentioning mermaid', 'We render mermaid diagrams and `mermaid` inline code.'],
    ['standard backtick fence', 'Intro\n```mermaid\nflowchart TD\n  A --> B\n```\nOutro'],
    ['tilde fence', '~~~mermaid\nsequenceDiagram\n  A->>B: hi\n~~~'],
    ['indented fence strips open indent', '  ```mermaid\n  flowchart LR\n    X --> Y\n  ```'],
    [
      'nested mermaid inside 4-backtick outer fence is ignored',
      '````markdown\n```mermaid\ngraph TD\n  A-->B\n```\n````',
    ],
    ['blockquoted mermaid falls back identically', '> ```mermaid\n> graph TD\n>   A --> B\n> ```'],
    [
      'multiple diagrams and non-mermaid code',
      '```ts\nconst mermaid = 1\n```\n```mermaid\ngraph LR\n  A-->B\n```\n```mermaid\nstateDiagram-v2\n  [*] --> S1\n```',
    ],
    ['unclosed mermaid fence at eof', '```mermaid\nflowchart TD\n  A --> B'],
    ['unclosed mermaid fence with trailing newline', '```mermaid\nflowchart TD\n  A --> B\n'],
    ['crlf line endings preserve raw value', '```mermaid\r\nflowchart TD\r\n  A --> B\r\n```\r\n'],
    ['indented fence with leading tab', '  ```mermaid\n\tA --> B\n  ```'],
    ['list-nested fence with 4-space closing fence', '- A\n  ```mermaid\n  A --> B\n    ```\n'],
    ['indented outer fence hides inner mermaid fence', '  ````markdown\n```mermaid\nA --> B\n```\n  ````'],
    ['info string with backtick is ignored per CommonMark', '```mermaid `bad`\nA --> B\n```'],
  ]

  for (const [name, md] of cases) {
    it(`matches parseMarkdown().diagrams for ${name}`, () => {
      expect(mermaidBlocksIn(md)).toEqual(parseMarkdown(md).diagrams)
    })
  }
})
