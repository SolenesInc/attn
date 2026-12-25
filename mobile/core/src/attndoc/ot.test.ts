import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { marshalAttnDocCanonical, parseAttnDocStrict } from './codec'
import { applyBlockOps, decodeBlockOp, transformBlockOps } from './ot'

const goldenDir = resolve(import.meta.dirname, '../../../../internal/attndoc/testdata/golden')
const readGolden = (name: string) => readFileSync(resolve(goldenDir, name), 'utf8')

describe('attndoc shared golden block OT vectors', () => {
  it('converges across both TP1 arms for sibling td cells, format, split, join, 2D pairs, deletes, replaces, and UTF-8 bytes', () => {
    const corpus = JSON.parse(readGolden('block_ot_vectors.json')) as {
      readonly converge: ReadonlyArray<{
        readonly name: string
        readonly initial: string
        readonly client_ops: ReadonlyArray<unknown>
        readonly server_ops: ReadonlyArray<unknown>
        readonly client_first: boolean
        readonly client_sends_no_old_text?: boolean
        readonly want: string
      }>
      readonly rejected: ReadonlyArray<{
        readonly name: string
        readonly initial: string
        readonly ops: ReadonlyArray<unknown>
        readonly error_contains: string
      }>
    }

    for (const tc of corpus.converge) {
      const base = parseAttnDocStrict(tc.initial)
      const clientOps = tc.client_ops.map(decodeBlockOp)
      const serverOps = tc.server_ops.map(decodeBlockOp)

      const afterServer = applyBlockOps(base, serverOps)
      const afterClient = applyBlockOps(base, clientOps)
      const committedClient = afterClient.committed.map((op) => {
        if (op.op !== 'replace' || !tc.client_sends_no_old_text) return op
        const { old_text: _, old_texts: __, ...bare } = op
        return bare
      })
      const transformedClient = transformBlockOps(committedClient, afterServer.committed, tc.client_first)
      const serverFirstDoc = applyBlockOps(afterServer.doc, transformedClient).doc
      expect(marshalAttnDocCanonical(serverFirstDoc), `${tc.name} (server-first)`).toBe(tc.want)

      const transformedServer = transformBlockOps(afterServer.committed, committedClient, !tc.client_first)
      const clientFirstDoc = applyBlockOps(afterClient.doc, transformedServer).doc
      expect(marshalAttnDocCanonical(clientFirstDoc), `${tc.name} (client-first TP1)`).toBe(tc.want)
    }

    for (const tc of corpus.rejected) {
      const base = parseAttnDocStrict(tc.initial)
      const ops = tc.ops.map(decodeBlockOp)
      expect(() => applyBlockOps(base, ops), tc.name).toThrow(new RegExp(tc.error_contains, 'i'))
    }
  })

  it('rejects hostile splice ranges, forbidden set_attr keys, and duplicate subtree ids', () => {
    const base = parseAttnDocStrict('{"v":1,"blocks":[\n  {"id":"b1","t":"p","c":["hello"]}\n]}\n')
    expect(() => applyBlockOps(base, [{ op: 'splice', block_id: 'b1', at: 0, del: -1, ins: '' }])).toThrow(
      /splice/i,
    )
    expect(() => applyBlockOps(base, [{ op: 'set_attr', block_id: 'b1', key: '', value: 'x' }])).toThrow(
      /set_attr/i,
    )
    expect(() =>
      applyBlockOps(base, [{ op: 'set_attr', block_id: 'b1', key: '__proto__', value: 'x' }]),
    ).toThrow(/set_attr/i)
    expect(() =>
      applyBlockOps(base, [
        {
          op: 'replace',
          block_id: 'b1',
          block: {
            id: 'b1',
            t: 'quote',
            kids: [
              { id: 'k1', t: 'p', c: [{ text: 'a', marks: [] }] },
              { id: 'k1', t: 'p', c: [{ text: 'b', marks: [] }] },
            ],
          },
        },
      ]),
    ).toThrow(/duplicate/i)
  })

  it('rebases or supersedes local splice based on wire-decoded replace old_text', () => {
    const cases: ReadonlyArray<{
      readonly name: string
      readonly initialText: string
      readonly spliceAt: number
      readonly replaceText: string
      readonly rawOldText: unknown
      readonly includeOldText: boolean
      readonly wantText: string
    }> = [
      {
        name: 'empty string old_text rebases local splice',
        initialText: '',
        spliceAt: 0,
        replaceText: 'Hi',
        rawOldText: '',
        includeOldText: true,
        wantText: 'Hi!',
      },
      {
        name: 'non-empty old_text rebases local splice',
        initialText: 'Hello',
        spliceAt: 5,
        replaceText: 'Say: Hello',
        rawOldText: 'Hello',
        includeOldText: true,
        wantText: 'Say: Hello!',
      },
      {
        name: 'omitted old_text supersedes local splice',
        initialText: 'Hello',
        spliceAt: 5,
        replaceText: 'Say: Hello',
        rawOldText: undefined,
        includeOldText: false,
        wantText: 'Say: Hello',
      },
      {
        name: 'null old_text supersedes local splice',
        initialText: 'Hello',
        spliceAt: 5,
        replaceText: 'Say: Hello',
        rawOldText: null,
        includeOldText: true,
        wantText: 'Say: Hello',
      },
    ]

    for (const tc of cases) {
      const base = parseAttnDocStrict(
        `{"v":1,"blocks":[\n  {"id":"b1","t":"p"${tc.initialText ? `,"c":[${JSON.stringify(tc.initialText)}]` : ''}}\n]}\n`,
      )
      const wireReplace = decodeBlockOp({
        op: 'replace',
        block_id: 'b1',
        block: { id: 'b1', t: 'p', c: [tc.replaceText] },
        ...(tc.includeOldText ? { old_text: tc.rawOldText } : {}),
      })
      const afterServer = applyBlockOps(base, [wireReplace])
      const rebasedClient = transformBlockOps(
        [{ op: 'splice', block_id: 'b1', at: tc.spliceAt, del: 0, ins: '!' }],
        [wireReplace],
        false,
      )
      const result = applyBlockOps(afterServer.doc, rebasedClient).doc
      expect(marshalAttnDocCanonical(result), tc.name).toBe(
        `{"v":1,"blocks":[\n  {"id":"b1","t":"p","c":[${JSON.stringify(tc.wantText)}]}\n]}\n`,
      )
    }
  })
})
