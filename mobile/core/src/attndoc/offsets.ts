export const utf8ToUtf16Offset = (text: string, utf8ByteOffset: number): number => {
  if (!Number.isInteger(utf8ByteOffset) || utf8ByteOffset < 0) {
    throw new RangeError(`utf-8 offset ${utf8ByteOffset} must be a non-negative integer`)
  }
  let bytes = 0
  let units = 0
  while (units < text.length) {
    if (bytes === utf8ByteOffset) return units
    const cp = text.codePointAt(units)!
    const stepBytes = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4
    const stepUnits = cp > 0xffff ? 2 : 1
    if (bytes + stepBytes > utf8ByteOffset) {
      throw new RangeError(`utf-8 offset ${utf8ByteOffset} is not on a scalar boundary`)
    }
    bytes += stepBytes
    units += stepUnits
  }
  if (bytes === utf8ByteOffset) return units
  throw new RangeError(`utf-8 offset ${utf8ByteOffset} out of range [0, ${bytes}]`)
}

export const utf16ToUtf8Offset = (text: string, utf16Offset: number): number => {
  if (!Number.isInteger(utf16Offset) || utf16Offset < 0 || utf16Offset > text.length) {
    throw new RangeError(`utf-16 offset ${utf16Offset} out of range [0, ${text.length}]`)
  }
  let bytes = 0
  let units = 0
  while (units < utf16Offset) {
    const cp = text.codePointAt(units)!
    const stepBytes = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4
    const stepUnits = cp > 0xffff ? 2 : 1
    if (units + stepUnits > utf16Offset) {
      throw new RangeError(`utf-16 offset ${utf16Offset} splits a surrogate pair`)
    }
    bytes += stepBytes
    units += stepUnits
  }
  return bytes
}
