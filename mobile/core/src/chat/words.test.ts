import { describe, expect, it } from 'vitest'
import type { ChatCallRow, ChatEndRow } from './rows.generated'
import {
  callSaid,
  callSubject,
  clockTime,
  endedWithout,
  isHeadingOnlyThought,
  pictureNames,
  thoughtPreview,
  waitingFor,
} from './words'

it.each([
  ['Match these', 2, ['Match these']],
  ['', 1, []],
  [
    '[Picture 2] like [Picture 1]?',
    2,
    [{ at: 1, label: 'Picture 2' }, ' like ', { at: 0, label: 'Picture 1' }, '?'],
  ],
  ['only [Picture 1], no [Picture 2]', 1, ['only ', { at: 0, label: 'Picture 1' }, ', no ', '[Picture 2]']],
  ['as `[Picture 1]` or [Picture 1](a.png)', 1, ['as ', '`[Picture 1]`', ' or [Picture 1](a.png)']],
])('splits %j with %i pictures at each picture it names', (text, count, pieces) => {
  expect(pictureNames(text, count)).toEqual(pieces)
})

it.each([
  [
    "a server's tool that its agent calls a command",
    { kind: 'execute', name: 'execute', server: 'github' },
    'Use github',
  ],
  ['a command', { kind: 'execute', name: 'execute' }, 'Run a command'],
  ['a tool of no kind', { kind: 'other', name: 'Notebook' }, 'Use Notebook'],
])('asks for %s by what the person decides on', (_, call, asks) => {
  expect(waitingFor(call as ChatCallRow)).toBe(asks)
})

const noon = new Date(2026, 11, 28, 12).getTime()
const resetsAt = noon / 1000 + 3600

it.each([
  [
    'names only its failure',
    {
      failure: {
        kind: 'rate_limited',
        text: 'The agent reached a usage limit.',
        steps: [],
        limit: 'Five-hour limit',
        resets_at: resetsAt,
      },
    },
  ],
  [
    'comes from a home before api 45',
    { reason: 'rate_limited', rateLimit: { name: 'Five-hour limit', resetsAt } },
  ],
])('says when the limit resets for an end that %s', (_, why) => {
  const end: ChatEndRow = { _tag: 'end', id: 'end/1', entry: 2, outcome: 'failed', ...(why as object) }
  expect(endedWithout(end, { id: 'claude', name: 'Claude Code' }, noon)).toBe(
    `The run failed: Five-hour limit resets at ${clockTime(resetsAt * 1000)}`,
  )
})

describe('isHeadingOnlyThought', () => {
  it.each([
    ['empty text', '', false, false],
    ['whitespace only', '   \n\t  ', false, false],
    ['single bold heading', '**Verifying race-condition behavior**', false, true],
    [
      'multiple bold headings separated by blank line',
      '**Verifying race-condition behavior**\n\n**Guarding helper termination**',
      false,
      true,
    ],
    ['bold headings separated by soft break', '**First**\n**Second**', false, true],
    ['bold heading with inline code', '**Inspecting `mobile/core/src/chat/words.ts`**', false, true],
    ['underscore bold heading', '__Checking process IDs__', false, true],
    ['ATX heading', '## Checking process IDs', false, true],
    ['ATX heading and bold subheading', '## Checking files\n\n**Reading words.ts**', false, true],
    [
      'bold heading followed by prose paragraph',
      '**Checking files**\n\nI will inspect words.ts.',
      false,
      false,
    ],
    ['bold span with inline prose', '**Checking** the files now', false, false],
    ['bold span with trailing punctuation outside strong', '**Checking**.', false, false],
    ['plain prose', 'The layout looks right, but Enter does nothing.', false, false],
    ['italic only', '*Checking files*', false, false],
    ['list containing bold item', '- **Checking files**', false, false],
    ['blockquote containing bold text', '> **Checking files**', false, false],
    ['thematic break', '---', false, false],
    ['unclosed bold when settled', '**Checking files', false, false],
    ['unclosed bold while streaming', '**Checking files', true, true],
    ['unclosed bold with trailing space while streaming', '**Checking files ', true, true],
    ['unclosed bold with partial closing asterisk while streaming', '**Checking files*', true, true],
    ['partial closing asterisk when settled', '**Checking files*', false, false],
    ['unclosed second bold paragraph while streaming', '**First**\n\n**Sec', true, true],
    ['unclosed second bold paragraph when settled', '**First**\n\n**Sec', false, false],
    ['unclosed underscore bold while streaming', '__Checking files', true, true],
    ['unclosed underscore bold when settled', '__Checking files', false, false],
    ['bare bold opener while streaming', '**', true, true],
    ['bare bold opener when settled', '**', false, false],
    ['second heading bare opener while streaming', '**First**\n\n**', true, true],
    ['prose before unclosed bold while streaming', 'Inspecting files.\n\n**Next', true, false],
    ['inline prose before unclosed bold while streaming', '**First** and **Sec', true, false],
    ['unclosed bold containing italic while streaming', '**Checking *italic*', true, true],
    ['indented code block with bold syntax', '    **literal**', false, false],
    ['indented code block with unclosed bold while streaming', '    **literal', true, false],
    ['tab-indented code block with bold syntax', '\t**literal**', false, false],
    ['heading followed by indented code block while streaming', '**First**\n\n    **literal', true, false],
    ['three-space indented bold heading', '   **Checking files**', false, true],
    ['leading blank line before bold heading', '\n\n**Checking files**', false, true],
  ] as const)('%s (%j, streaming=%s) -> %s', (_, text, streaming, expected) => {
    expect(isHeadingOnlyThought(text, streaming)).toBe(expected)
  })
})

describe('thoughtPreview', () => {
  it.each([
    ['empty text', '', 'first', false, ''],
    ['single bold heading', '**Checking process IDs**', 'first', false, 'Checking process IDs'],
    [
      'multi-block first mode appends ellipsis',
      '**Verifying race-condition behavior**\n\n**Guarding helper termination**',
      'first',
      false,
      'Verifying race-condition behavior …',
    ],
    [
      'multi-block latest mode picks newest block without ellipsis',
      '**Verifying race-condition behavior**\n\n**Guarding helper termination**',
      'latest',
      false,
      'Guarding helper termination',
    ],
    [
      'ATX heading and prose with inline code in first mode',
      '## Checking `words.ts`\n\nI will inspect `items.ts`.',
      'first',
      false,
      'Checking words.ts …',
    ],
    [
      'ATX heading and prose with inline code in latest mode',
      '## Checking `words.ts`\n\nI will inspect `items.ts`.',
      'latest',
      false,
      'I will inspect items.ts.',
    ],
    ['bold heading with inline code', '**Inspecting `words.ts`**', 'latest', false, 'Inspecting words.ts'],
    ['streaming unclosed second heading in latest mode', '**First**\n\n**Sec', 'latest', true, 'Sec'],
    ['streaming unclosed second heading in first mode', '**First**\n\n**Sec', 'first', true, 'First …'],
    ['streaming trailing bare opener keeps previous heading', '**First**\n\n**', 'latest', true, 'First'],
    ['streaming bare opener alone is empty', '**', 'latest', true, ''],
    [
      'list items preview first item with ellipsis',
      '- First item\n- Second item',
      'first',
      false,
      'First item …',
    ],
    ['soft line breaks collapse to spaces', 'Line one\nline two', 'first', false, 'Line one line two'],
    ['indented code block preserves literal asterisks', '    **literal**', 'first', false, '**literal**'],
    [
      'indented code block preserves literal asterisks in latest mode',
      '    **literal**',
      'latest',
      true,
      '**literal**',
    ],
  ] as const)('%s -> %j', (_, text, mode, streaming, expected) => {
    expect(thoughtPreview(text, mode, streaming)).toBe(expected)
  })
})

describe('callSaid', () => {
  const exec = (more: Partial<ChatCallRow> = {}): ChatCallRow => ({
    _tag: 'call',
    id: 'c',
    entry: 1,
    kind: 'execute',
    name: 'Bash',
    status: 'done',
    subject: 'git status',
    summary: 'Check git status',
    ...more,
  })

  it.each([
    ['execute with distinct summary and subject', exec(), 'Check git status'],
    ['execute without subject', exec({ subject: undefined }), undefined],
    ['execute with blank subject', exec({ subject: '   ' }), undefined],
    ['execute without summary', exec({ summary: undefined }), undefined],
    ['execute with summary matching subject case-insensitively', exec({ summary: 'GIT STATUS' }), undefined],
    ['execute with tool name plus subject', exec({ summary: 'Bash git status' }), undefined],
    ['execute with verb plus subject (Run)', exec({ summary: 'Run git status' }), undefined],
    ['execute with verb plus subject (Ran)', exec({ summary: 'Ran git status' }), undefined],
    ['execute with verb plus subject (Running)', exec({ summary: 'Running git status' }), undefined],
    ['server execute tool', exec({ server: 'github' }), undefined],
    [
      'non-execute tool',
      exec({ kind: 'read', name: 'Read', subject: 'a.ts', summary: 'Inspect a' }),
      undefined,
    ],
  ] as const)('%s -> %j', (_, call, expected) => {
    expect(callSaid(call)).toBe(expected)
  })

  it('keeps callSubject returning the raw shell command for approvals', () => {
    expect(callSubject(exec())).toBe('git status')
  })
})
