import type { HomeGatewaySeedMention } from '../homeGateway/generated'
import type { MentionIndex, MentionPiece } from '../mentions'

const NAME_CHAR = '[A-Za-z0-9_-]'
const NAME_CHAR_NOT = '[^A-Za-z0-9_-]'

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

export function createSeedMentionIndex(mentions: readonly HomeGatewaySeedMention[]): MentionIndex | null {
  if (mentions.length === 0) return null
  const seedIdByName = new Map(mentions.map(({ text, seed_id }) => [text, seed_id]))
  const alternatives = [...seedIdByName.keys()]
    .sort((a, b) => b.length - a.length)
    .map(escapeRegExp)
    .join('|')
  const pattern = new RegExp(`(^|${NAME_CHAR_NOT})(${alternatives})(?!${NAME_CHAR})`, 'g')
  return {
    split(text) {
      const pieces: MentionPiece[] = []
      let last = 0
      for (const match of text.matchAll(pattern)) {
        const name = match[2]
        const seedId = seedIdByName.get(name)
        if (!seedId) continue
        const start = (match.index ?? 0) + match[1].length
        if (start > last) pieces.push(text.slice(last, start))
        pieces.push({ mention: { kind: 'seed', id: seedId }, text: name })
        last = start + name.length
      }
      if (last === 0) return [text]
      if (last < text.length) pieces.push(text.slice(last))
      return pieces
    },
  }
}
