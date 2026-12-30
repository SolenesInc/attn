export const byteDifference = (actual: Uint8Array, expected: Uint8Array): string | null => {
  if (Buffer.compare(actual, expected) === 0) return null
  if (actual.length !== expected.length) return `byte length ${actual.length}, expected ${expected.length}`
  for (let index = 0; index < expected.length; index++)
    if (actual[index] !== expected[index])
      return `first differing byte at index ${index}: got ${actual[index]}, expected ${expected[index]}`
  return null
}
