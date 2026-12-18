import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { marshalAttnDocCanonical, parseAttnDocStrict, parseAttnDocTolerant } from './codec'
import { utf16ToUtf8Offset, utf8ToUtf16Offset } from './offsets'

const goldenDir = resolve(import.meta.dirname, '../../../../internal/attndoc/testdata/golden')
const readGolden = (name: string) => readFileSync(resolve(goldenDir, name), 'utf8')

describe('attndoc shared golden corpus', () => {
  it('round-trips full.attndoc and unknowns.attndoc byte-for-byte preserving unknown blocks, attrs, and marks', () => {
    for (const file of ['full.attndoc', 'unknowns.attndoc']) {
      const raw = readGolden(file)
      const doc = parseAttnDocStrict(raw)
      expect(marshalAttnDocCanonical(doc)).toBe(raw)
    }
  })

  it('repairs duplicate and missing block IDs deterministically and flags malformed external files for raw fallback', () => {
    const dupRaw = readGolden('duplicate_ids.attndoc')
    expect(() => parseAttnDocStrict(dupRaw)).toThrow()
    const repaired = parseAttnDocTolerant(dupRaw)
    expect(repaired.ok).toBe(true)
    if (repaired.ok) {
      expect(repaired.repairedIds).toHaveLength(4)
      expect(marshalAttnDocCanonical(repaired.doc)).toBe(readGolden('duplicate_ids.repaired.attndoc'))
    }

    for (const [file, reason] of [
      ['malformed_json.attndoc', 'invalid_json'],
      ['conflict_markers.attndoc', 'conflict_markers'],
      ['unsupported_version.attndoc', 'unsupported_version'],
    ] as const) {
      const result = parseAttnDocTolerant(readGolden(file))
      expect(result.ok).toBe(false)
      if (!result.ok) expect(result.reason).toBe(reason)
    }

    const parity = JSON.parse(readGolden('parity_cases.json')) as {
      readonly invalid: ReadonlyArray<{
        readonly name: string
        readonly raw: string
        readonly reason: string
      }>
      readonly canonical: ReadonlyArray<{
        readonly name: string
        readonly raw: string
        readonly want: string
      }>
    }
    for (const tc of parity.invalid) {
      const result = parseAttnDocTolerant(tc.raw)
      expect(result.ok, tc.name).toBe(false)
      if (!result.ok) expect(result.reason, tc.name).toBe(tc.reason)
    }
    for (const tc of parity.canonical) {
      const doc = parseAttnDocStrict(tc.raw)
      expect(marshalAttnDocCanonical(doc), tc.name).toBe(tc.want)
    }
  })

  it('matches UTF-8 byte offsets and UTF-16 code-unit offsets across multi-byte glyphs and emoji', () => {
    const cases = JSON.parse(readGolden('offsets.json')) as ReadonlyArray<{
      readonly name: string
      readonly text: string
      readonly pairs: ReadonlyArray<{ readonly utf8: number; readonly utf16: number }>
    }>
    for (const tc of cases) {
      for (const pair of tc.pairs) {
        expect(utf8ToUtf16Offset(tc.text, pair.utf8), `${tc.name} utf8->utf16 ${pair.utf8}`).toBe(pair.utf16)
        expect(utf16ToUtf8Offset(tc.text, pair.utf16), `${tc.name} utf16->utf8 ${pair.utf16}`).toBe(pair.utf8)
      }
    }
  })
})
