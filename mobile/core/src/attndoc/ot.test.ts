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
      const transformedClient = transformBlockOps(clientOps, afterServer.committed, tc.client_first)
      const serverFirstDoc = applyBlockOps(afterServer.doc, transformedClient).doc
      expect(marshalAttnDocCanonical(serverFirstDoc), `${tc.name} (server-first)`).toBe(tc.want)

      const afterClient = applyBlockOps(base, clientOps)
      const transformedServer = transformBlockOps(serverOps, afterClient.committed, !tc.client_first)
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
})
