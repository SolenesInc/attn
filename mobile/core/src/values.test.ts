import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { readValue, wantedBy } from './values'

type Case = {
  readonly typed: string
  readonly gives?: string | number
  readonly refuses?: string
} & Readonly<Record<string, unknown>>

const { reads } = JSON.parse(
  readFileSync(new URL('../../../rust/attn-values/testdata/values.json', import.meta.url), 'utf8'),
) as { readonly reads: ReadonlyArray<Case> }

describe('a typed value, which a computer reads the same', () => {
  it.each(reads.map((one) => [JSON.stringify(one), one] as const))('%s', (_, one) => {
    const expected = one.refuses === undefined ? { value: one.gives } : { refused: one.refuses }
    expect(readValue(wantedBy(one), one.typed)).toEqual(expected)
  })
})
