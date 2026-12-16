import { KITTY_IMAGE_FORMAT_NAMES } from 'attn-phone-core/goValues.generated'

export type KittyPixelFormat = (typeof KITTY_IMAGE_FORMAT_NAMES)[number]

const FORMATS_BY_CODE: readonly KittyPixelFormat[] = KITTY_IMAGE_FORMAT_NAMES

export const KITTY_FORMAT_BYTES_PER_PIXEL: Readonly<Record<KittyPixelFormat, number>> = {
  rgb: 3,
  rgba: 4,
  gray_alpha: 2,
  gray: 1,
}

export function kittyPixelFormatFromCode(code: number): KittyPixelFormat | null {
  return FORMATS_BY_CODE[code] ?? null
}

export function kittyPixelFormatFromName(name: string): KittyPixelFormat | null {
  return (FORMATS_BY_CODE as readonly string[]).includes(name) ? (name as KittyPixelFormat) : null
}
