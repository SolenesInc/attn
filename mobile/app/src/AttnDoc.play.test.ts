import { Locator, TestHost } from '@effect/ui/testing'
import { assert, beforeEach, describe, it } from '@effect/vitest'
import { vi } from 'vitest'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { marshalAttnDocCanonical, type AttnDoc } from 'attn-phone-core/attndoc/codec'
import { toBase64 } from 'attn-phone-core/bytes'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import type { Pairing } from 'attn-phone-core/pairing'
import { Effect } from 'effect'

const parsedMarkdownInputs: Array<string> = []

vi.mock('attn-phone-core/asks/markdown', async (importOriginal) => {
  const actual = await importOriginal<typeof import('attn-phone-core/asks/markdown')>()
  return {
    ...actual,
    parsedMarkdown: (markdown: string) => {
      parsedMarkdownInputs.push(markdown)
      return actual.parsedMarkdown(markdown)
    },
    keepParsed: (markdowns: Iterable<string>) => {
      const list = [...markdowns]
      parsedMarkdownInputs.push(...list)
      return actual.keepParsed(list)
    },
    visualsOf: (markdowns: ReadonlyArray<string>) => {
      parsedMarkdownInputs.push(...markdowns)
      return actual.visualsOf(markdowns)
    },
  }
})

import { now, personal, phone, role, testId, type World } from './world'

const seed = (id: string, title: string, fields: Partial<GardenSeed> = {}): GardenSeed => ({
  id,
  slug: title.toLowerCase().replaceAll(' ', '-'),
  title,
  status: 'planted',
  tender: null,
  claimed: false,
  ready: true,
  plotId: null,
  waitsFor: [],
  progress: null,
  checks: null,
  stateChangedAt: now - 60_000,
  reason: null,
  wait: null,
  ...fields,
})

const richSeed = seed('s-rich', 'Relay reconnect design', { status: 'growing' })
const targetSeed = seed('s-target', 'Linked target seed')

const shaOf = (text: string) => bytesToHex(sha256(new TextEncoder().encode(text)))

const baseDetail = (target: GardenSeed, fields: Partial<SeedDetail> = {}): SeedDetail => ({
  seed: target,
  body: '',
  bodyTooLarge: null,
  bodyDocJson: null,
  bodyDocSha256: null,
  bodyDocTooLarge: null,
  checks: [],
  children: [],
  log: [],
  logTotal: 0,
  ...fields,
})

const richDoc: AttnDoc = {
  v: 1,
  page: { width: 'wide' },
  blocks: [
    { id: 'b_h1', t: 'h1', c: [{ text: 'Relay reconnect design', marks: [] }] },
    {
      id: 'b_chips',
      t: 'p',
      c: [
        { text: 'Same profile: ', marks: [] },
        { text: 'Fallback target', marks: [{ tag: 'seed', args: ['s-target'] }] },
        { text: ' · Cross profile: ', marks: [] },
        { text: 'Secret work seed', marks: [{ tag: 'seed', args: ['s-target', 'p-work'] }] },
        { text: ' · Missing: ', marks: [] },
        { text: 'Archived seed', marks: [{ tag: 'seed', args: ['s-missing'] }] },
        { text: ' · ', marks: [] },
        {
          text: 'bold note',
          marks: [
            { tag: 'b', args: [] },
            { tag: 'future_mark', args: [{ k: 'v' }] },
          ],
        },
      ],
    },
    {
      id: 'b_tbl',
      t: 'table',
      attrs: {
        col_order: ['c1', 'c2', 'c3'],
        cols: {
          c1: { align: 'left', w: 28, bg: 'blue' },
          c2: { align: 'center', w: 22 },
          c3: { align: 'right', w: 50 },
        },
      },
      kids: [
        {
          id: 'r_1',
          t: 'tr',
          attrs: { header: true },
          kids: [
            { id: 'td_1', t: 'td', attrs: { col: 'c1' }, c: [{ text: 'Option', marks: [] }] },
            { id: 'td_2', t: 'td', attrs: { col: 'c2' }, c: [{ text: 'p95', marks: [] }] },
            { id: 'td_3', t: 'td', attrs: { col: 'c3' }, c: [{ text: 'Notes', marks: [] }] },
          ],
        },
        {
          id: 'r_2',
          t: 'tr',
          kids: [
            {
              id: 'td_4',
              t: 'td',
              attrs: { col: 'c1' },
              c: [{ text: 'Keepalive', marks: [{ tag: 'b', args: [] }] }],
            },
            { id: 'td_5', t: 'td', attrs: { col: 'c2', bg: 'green' }, c: [{ text: '1.1 s', marks: [] }] },
            { id: 'td_6', t: 'td', attrs: { col: 'c3' }, c: [{ text: 'Fast redial', marks: [] }] },
          ],
        },
        {
          id: 'r_3',
          t: 'tr',
          kids: [
            { id: 'td_7', t: 'td', attrs: { col: 'c1' }, c: [{ text: 'Backoff', marks: [] }] },
            { id: 'td_8', t: 'td', attrs: { col: 'c3' }, c: [{ text: 'Only col 3', marks: [] }] },
          ],
        },
      ],
    },
    {
      id: 'b_cols',
      t: 'columns',
      attrs: { widths: [58, 42] },
      kids: [
        {
          id: 'b_col1',
          t: 'col',
          kids: [
            {
              id: 'b_callout',
              t: 'callout',
              attrs: { tone: 'warning' },
              kids: [
                {
                  id: 'b_todo_1',
                  t: 'todo',
                  attrs: { checked: true },
                  c: [{ text: 'Measure idle drain', marks: [] }],
                },
                {
                  id: 'b_todo_2',
                  t: 'todo',
                  attrs: { checked: false },
                  c: [{ text: 'Verify LTE handoff', marks: [] }],
                },
              ],
            },
          ],
        },
        {
          id: 'b_col2',
          t: 'col',
          kids: [
            {
              id: 'b_toggle',
              t: 'toggle',
              attrs: { collapsed: true },
              c: [{ text: 'Rollout details', marks: [] }],
              kids: [
                {
                  id: 'b_toggle_p',
                  t: 'p',
                  c: [{ text: 'Ship behind relay_v2 first.', marks: [] }],
                },
              ],
            },
          ],
        },
      ],
    },
    {
      id: 'b_mermaid',
      t: 'mermaid',
      c: [{ text: 'graph LR\n  A-->B', marks: [] }],
    },
    {
      id: 'b_unknown',
      t: 'future_card',
      attrs: { accent: 'cyan' },
      c: [{ text: 'Future card fallback', marks: [] }],
      kids: [{ id: 'b_unknown_p', t: 'p', c: [{ text: 'Nested inside unknown card', marks: [] }] }],
    },
  ],
}

const richDocJson = marshalAttnDocCanonical(richDoc)

const online = (w: World, pairing: Pairing, api: number, seeds: ReadonlyArray<GardenSeed>) =>
  Effect.gen(function* () {
    yield* w.home(pairing).welcome(api)
    yield* w.home(pairing).sessions([])
    yield* w.home(pairing).garden(seeds)
  })

const inGarden = <E>(
  api: number,
  seeds: ReadonlyArray<GardenSeed>,
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* online(w, personal, api, seeds)
      yield* w.press(role('tab', 'Garden'))
      yield* body(w)
    }),
  )

const sentCommands = (w: World, cmd: string) => w.sent(cmd).map(({ command }) => command)

describe('native phone attn doc renderer for Seeds', () => {
  beforeEach(() => {
    parsedMarkdownInputs.length = 0
  })

  it.effect(
    'renders tables, callouts, toggles, stacked columns, chips, diagrams, and unknown blocks with zero Markdown parsing of A1 bodies',
    () =>
      inGarden(26, [richSeed, targetSeed], (w) =>
        Effect.gen(function* () {
          yield* w.press(role('button', 'Relay reconnect design'))
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, {
              bodyDocJson: richDocJson,
              bodyDocSha256: shaOf(richDocJson),
              log: [
                {
                  id: 'n1',
                  kind: 'handoff',
                  body: 'Check **markdown** log entry.',
                  author: 'orchestrator',
                  createdAt: now - 60_000,
                },
              ],
              logTotal: 1,
            }),
          )

          assert.isAbove(parsedMarkdownInputs.length, 0)
          assert.deepStrictEqual([...new Set(parsedMarkdownInputs)], ['Check **markdown** log entry.'])

          yield* w.expect(testId('attndoc-body')).toExist()
          yield* w.expect(role('header', 'Relay reconnect design')).toExist()
          yield* w.expect(testId('attndoc-callout')).toExist()
          yield* w.expect(Locator.text('WARNING')).toExist()
          yield* w.expect(testId('attndoc-columns')).toExist()
          assert.strictEqual(yield* w.prop(testId('attndoc-columns'), 'flexDirection'), 'column')
          yield* w.expect(testId('attndoc-col')).toHaveCount(2)
          yield* w.expect(testId('attndoc-unknown-block')).toExist()
          yield* w.expect(Locator.text('Unsupported block (future_card)')).toExist()
          yield* w.expect(Locator.text('Future card fallback')).toExist()
          yield* w.expect(Locator.text('Nested inside unknown card')).toExist()

          assert.strictEqual(yield* w.prop(testId('attndoc-table-scroll'), 'horizontal'), true)
          const cells = yield* w.all(testId('attndoc-table-cell'))
          assert.strictEqual(cells.length, 9)
          const w0 = cells[0]?.props?.['width'] as number
          const w1 = cells[1]?.props?.['width'] as number
          const w2 = cells[2]?.props?.['width'] as number
          assert.isAbove(w2, w0)
          assert.isAbove(w0, w1)
          const cellTextAlign = (idx: number) => {
            const child = cells[idx]?.children?.[0]
            return child && 'props' in child ? child.props?.['textAlign'] : undefined
          }
          assert.strictEqual(cellTextAlign(0), 'left')
          assert.strictEqual(cellTextAlign(1), 'center')
          assert.strictEqual(cellTextAlign(2), 'right')
          const bodyCol1Bg = cells[3]?.props?.['backgroundColor']
          const bodyCol2Bg = cells[4]?.props?.['backgroundColor']
          assert.isString(bodyCol1Bg)
          assert.isString(bodyCol2Bg)
          assert.notStrictEqual(bodyCol1Bg, bodyCol2Bg)
          assert.strictEqual(Locator.textOf(cells[6] as never), 'Backoff')
          assert.strictEqual(Locator.textOf(cells[7] as never), '')
          assert.strictEqual(Locator.textOf(cells[8] as never), 'Only col 3')

          yield* w.expect(Locator.text('Ship behind relay_v2 first.')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(testId('attndoc-toggle'), 'accessibilityState'), {
            expanded: false,
          })
          yield* w.press(testId('attndoc-toggle'))
          yield* w.expect(Locator.text('Ship behind relay_v2 first.')).toExist()
          assert.deepStrictEqual(yield* w.prop(testId('attndoc-toggle'), 'accessibilityState'), {
            expanded: true,
          })
          yield* w.press(testId('attndoc-toggle'))
          yield* w.expect(Locator.text('Ship behind relay_v2 first.')).toBeAbsent()

          assert.strictEqual((yield* w.all(testId('diagram-renderer'))).length, 1)
          yield* w.fire(testId('diagram-renderer'), 'message', {
            data: JSON.stringify({ svg: '<svg viewBox="0 0 120 60" data-a1="1"></svg>' }),
          })
          yield* w.expect(testId('ask-diagram')).toExist()
          assert.deepStrictEqual([...new Set(parsedMarkdownInputs)], ['Check **markdown** log entry.'])

          yield* w.expect(testId('attndoc-seed-chip')).toHaveCount(1)
          yield* w.expect(Locator.text(' s-target · Linked target seed ')).toExist()
          yield* w.expect(testId('attndoc-chip-fallback')).toHaveCount(2)
          yield* w.expect(Locator.text(' Secret work seed ')).toExist()
          yield* w.expect(Locator.text(' Archived seed ')).toExist()

          yield* w.press(testId('attndoc-seed-chip'))
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === targetSeed.id),
            baseDetail(targetSeed, {
              bodyDocJson: marshalAttnDocCanonical({
                v: 1,
                blocks: [{ id: 'b_t1', t: 'p', c: [{ text: 'Opened linked seed.', marks: [] }] }],
              }),
            }),
          )
          yield* w.expect(Locator.text('Opened linked seed.')).toExist()
          assert.deepStrictEqual([...new Set(parsedMarkdownInputs)], ['Check **markdown** log entry.'])
        }),
      ),
  )

  it.effect(
    'toggles checklists via targeted seed_block_toggle with body_doc_sha256 and reverts on refusal',
    () =>
      inGarden(26, [richSeed, targetSeed], (w) =>
        Effect.gen(function* () {
          const initialSha = shaOf(richDocJson)
          yield* w.press(role('button', 'Relay reconnect design'))
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, { bodyDocJson: richDocJson, bodyDocSha256: initialSha }),
          )
          assert.deepStrictEqual(parsedMarkdownInputs, [])

          const targetCheckbox = role('checkbox', 'Verify LTE handoff')
          assert.deepStrictEqual(yield* w.prop(targetCheckbox, 'accessibilityState'), {
            checked: false,
            disabled: false,
          })

          yield* w.press(targetCheckbox)
          assert.deepStrictEqual(yield* w.prop(targetCheckbox, 'accessibilityState'), {
            checked: true,
            disabled: true,
          })
          assert.deepStrictEqual(sentCommands(w, 'seed_block_toggle'), [
            {
              cmd: 'seed_block_toggle',
              seed_id: richSeed.id,
              block_id: 'b_todo_2',
              checked: true,
              body_doc_sha256: initialSha,
            },
          ])

          const updatedSha = 'deadbeef'.repeat(8)
          yield* w.replyTo(
            w.home(personal).request('seed_block_toggle', (command) => command['block_id'] === 'b_todo_2'),
            { event: 'seed_result', seed_id: richSeed.id, body_doc_sha256: updatedSha },
          )
          assert.deepStrictEqual(yield* w.prop(targetCheckbox, 'accessibilityState'), {
            checked: true,
            disabled: false,
          })

          yield* w.press(targetCheckbox)
          assert.deepStrictEqual(sentCommands(w, 'seed_block_toggle')[1], {
            cmd: 'seed_block_toggle',
            seed_id: richSeed.id,
            block_id: 'b_todo_2',
            checked: false,
            body_doc_sha256: updatedSha,
          })
          yield* w.replyTo(
            w.home(personal).request('seed_block_toggle', (command) => command['block_id'] === 'b_todo_2'),
            {
              event: 'seed_result',
              seed_id: richSeed.id,
              error: 's-rich body changed; refresh before toggling',
            },
          )
          assert.deepStrictEqual(yield* w.prop(targetCheckbox, 'accessibilityState'), {
            checked: true,
            disabled: false,
          })
          yield* w.expect(Locator.text('Not updated: s-rich body changed; refresh before toggling')).toExist()

          yield* w.press(targetCheckbox)
          const pendingToggle = w
            .home(personal)
            .request('seed_block_toggle', (command) => command['block_id'] === 'b_todo_2')
          const desktopDocJson = marshalAttnDocCanonical({
            v: 1,
            blocks: [
              {
                id: 'b_todo_2',
                t: 'todo',
                attrs: { checked: true },
                c: [{ text: 'Verify LTE handoff (edited on desktop)', marks: [] }],
              },
            ],
          })
          const desktopSha = shaOf(desktopDocJson)
          yield* w.home(personal).seedChanged(richSeed.id)
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, { bodyDocJson: desktopDocJson, bodyDocSha256: desktopSha }),
          )
          yield* w.replyTo(pendingToggle, {
            event: 'seed_result',
            seed_id: richSeed.id,
            body_doc_sha256: 'staleold'.repeat(8),
          })
          yield* w.expect(Locator.text('Verify LTE handoff (edited on desktop)')).toExist()
          yield* w.press(role('checkbox', 'Verify LTE handoff (edited on desktop)'))
          assert.strictEqual(sentCommands(w, 'seed_block_toggle')[3]?.['body_doc_sha256'], desktopSha)
          assert.deepStrictEqual(parsedMarkdownInputs, [])
        }),
      ),
  )

  it.effect(
    'streams oversized >65 KiB A1 seeds with format="attndoc", restarts on mismatch, and uses post-mismatch SHA for toggles',
    () =>
      inGarden(26, [richSeed], (w) =>
        Effect.gen(function* () {
          const bigDoc1: AttnDoc = {
            v: 1,
            blocks: [
              { id: 'b_big_h1', t: 'h1', c: [{ text: 'First big plan', marks: [] }] },
              ...Array.from({ length: 180 }, (_, idx) => ({
                id: `b_p_${idx}`,
                t: 'p',
                c: [{ text: `Chunk ${idx} — 日本語 🚀 ${'plan '.repeat(60)}`, marks: [] }],
              })),
            ],
          }
          const bigJson1 = marshalAttnDocCanonical(bigDoc1)
          const bigBytes1 = new TextEncoder().encode(bigJson1)
          assert.isAbove(bigBytes1.length, 65_536)
          const bigSha1 = bytesToHex(sha256(bigBytes1))

          const bigDoc2: AttnDoc = {
            v: 1,
            blocks: [
              { id: 'b_big_h2', t: 'h1', c: [{ text: 'Restarted big A1 plan', marks: [] }] },
              {
                id: 'b_big_todo',
                t: 'todo',
                attrs: { checked: false },
                c: [{ text: 'Confirm chunked toggle', marks: [] }],
              },
              ...Array.from({ length: 200 }, (_, idx) => ({
                id: `b_p2_${idx}`,
                t: 'p',
                c: [{ text: `Revised ${idx} ${'body '.repeat(65)}`, marks: [] }],
              })),
            ],
          }
          const bigJson2 = marshalAttnDocCanonical(bigDoc2)
          const bigBytes2 = new TextEncoder().encode(bigJson2)
          assert.isAbove(bigBytes2.length, 65_536)
          const bigSha2 = bytesToHex(sha256(bigBytes2))

          yield* w.press(role('button', 'Relay reconnect design'))
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, {
              bodyDocTooLarge: { bytes: bigBytes1.length, limit: 65_514 },
            }),
            { bodyDocSha256: bigSha1 },
          )

          const chunkSize = 40_960
          const firstReq = w
            .home(personal)
            .request('seed_body_get', (command) => command['offset'] === 0 && command['format'] === 'attndoc')
          yield* w.replyTo(firstReq, {
            event: 'seed_body_chunk',
            seed_id: richSeed.id,
            offset: 0,
            size: bigBytes1.length,
            body_sha256: bigSha1,
            data_base64: toBase64(bigBytes1.subarray(0, chunkSize)),
          })
          for (let offset = chunkSize; offset < bigBytes1.length; offset += chunkSize) {
            yield* w.replyTo(
              w
                .home(personal)
                .request(
                  'seed_body_get',
                  (command) =>
                    command['offset'] === offset &&
                    command['body_sha256'] === bigSha1 &&
                    command['format'] === 'attndoc',
                ),
              {
                event: 'seed_body_mismatch',
                seed_id: richSeed.id,
                body_sha256: bigSha2,
                size: bigBytes2.length,
              },
            )
          }

          for (let offset = 0; offset < bigBytes2.length; offset += chunkSize) {
            yield* w.replyTo(
              w
                .home(personal)
                .request(
                  'seed_body_get',
                  (command) =>
                    command['offset'] === offset &&
                    command['body_sha256'] === bigSha2 &&
                    command['format'] === 'attndoc',
                ),
              {
                event: 'seed_body_chunk',
                seed_id: richSeed.id,
                offset,
                size: bigBytes2.length,
                body_sha256: bigSha2,
                data_base64: toBase64(bigBytes2.subarray(offset, offset + chunkSize)),
              },
            )
          }

          yield* w.expect(role('header', 'Restarted big A1 plan')).toExist()
          assert.deepStrictEqual(parsedMarkdownInputs, [])

          yield* w.press(role('checkbox', 'Confirm chunked toggle'))
          assert.deepStrictEqual(sentCommands(w, 'seed_block_toggle'), [
            {
              cmd: 'seed_block_toggle',
              seed_id: richSeed.id,
              block_id: 'b_big_todo',
              checked: true,
              body_doc_sha256: bigSha2,
            },
          ])
        }),
      ),
  )

  it.effect(
    'disables checklist toggles while offline and shows fallback notice for unsupported schema version',
    () =>
      inGarden(26, [richSeed], (w) =>
        Effect.gen(function* () {
          yield* w.press(role('button', 'Relay reconnect design'))
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, { bodyDocJson: richDocJson, bodyDocSha256: shaOf(richDocJson) }),
          )
          yield* w.home(personal).offline()
          assert.deepStrictEqual(
            yield* w.prop(role('checkbox', 'Verify LTE handoff'), 'accessibilityState'),
            {
              checked: false,
              disabled: true,
            },
          )
          assert.deepStrictEqual(sentCommands(w, 'seed_block_toggle'), [])

          yield* w.home(personal).welcome(26)
          yield* w.home(personal).garden([richSeed])
          yield* w.seedDetail(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
            baseDetail(richSeed, { bodyDocJson: '{"v":99,"blocks":[]}' }),
          )
          yield* w.expect(testId('attndoc-fallback')).toExist()
          yield* w.expect(Locator.text('Update attn on your phone')).toExist()
          assert.deepStrictEqual(parsedMarkdownInputs, [])
        }),
      ),
  )

  it.effect('falls back to Markdown.ts for older homes that omit body_doc_json', () =>
    inGarden(24, [richSeed], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Relay reconnect design'))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === richSeed.id),
          baseDetail(richSeed, {
            body: '# Old home plan\n\nRendered via **Markdown**.',
          }),
        )
        yield* w.expect(role('header', 'Old home plan')).toExist()
        yield* w.expect(testId('attndoc-body')).toBeAbsent()
        assert.include(parsedMarkdownInputs, '# Old home plan\n\nRendered via **Markdown**.')
      }),
    ),
  )
})
