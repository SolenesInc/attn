export type Mention = { readonly kind: 'seed' | 'session' | 'bot'; readonly id: string }

export type MentionPiece = string | { readonly mention: Mention; readonly text: string }

export interface MentionIndex {
  readonly split: (text: string) => ReadonlyArray<MentionPiece>
}

/** The seeds and sessions a text names by id, and its words that may be a seed's slug. The phone may have to ask the home about each. */
export type MentionedIds = {
  readonly seeds: ReadonlyArray<string>
  readonly sessions: ReadonlyArray<string>
  readonly slugs: ReadonlyArray<string>
}

const address = /^attn:\/\/(seed|session|bot)\/([A-Za-z0-9-]+)$/

// A seed id never holds i, l, o or u: `Alphabet` in internal/shortid.
const wholeId =
  '(?:(s-[0-9a-hjkmnp-tv-z]{6})|([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}))(?![A-Za-z0-9_])'

const bareIds = new RegExp(`(?<![A-Za-z0-9_])${wholeId}`, 'g')

const onlyId = new RegExp(`^${wholeId}$`)

const slugShaped = /(?<![A-Za-z0-9_-])[a-z0-9]+(?:-[a-z0-9]+)+(?![A-Za-z0-9_-])/g

const addresses = new RegExp(`(?<=attn://(?:seed|session)/)${wholeId}`, 'g')

export const mentionOf = (href: string): Mention | null => {
  const match = address.exec(href)
  return match ? { kind: match[1] as Mention['kind'], id: match[2]! } : null
}

const bareMention = (match: RegExpMatchArray): Mention =>
  match[1] === undefined ? { kind: 'session', id: match[2]! } : { kind: 'seed', id: match[1] }

const slugWords = (text: string) =>
  Array.from(text.matchAll(slugShaped)).filter(([word]) => !onlyId.test(word))

/**
 * Finds each whole seed id and session id that a text writes as a word, and each word that `seedNamed` knows as
 * a seed's slug. A word that is no seed's slug gives way to the ids inside it.
 */
export const wordIndex = (seedNamed: (slug: string) => string | null): MentionIndex => ({
  split: (text) => {
    const found = new Map<number, { readonly mention: Mention; readonly text: string }>()
    for (const match of text.matchAll(bareIds))
      found.set(match.index, { mention: bareMention(match), text: match[0] })
    for (const { 0: slug, index } of slugWords(text)) {
      const id = seedNamed(slug)
      if (id !== null) found.set(index, { mention: { kind: 'seed', id }, text: slug })
    }
    const pieces: Array<MentionPiece> = []
    let last = 0
    for (const [at, piece] of Array.from(found).sort(([a], [b]) => a - b)) {
      if (at < last) continue
      if (at > last) pieces.push(text.slice(last, at))
      pieces.push(piece)
      last = at + piece.text.length
    }
    if (last < text.length) pieces.push(text.slice(last))
    return pieces
  },
})

/** The mention that is the whole of a text, as an agent writes it in inline code. */
export const mentionOfWhole = (mentions: MentionIndex | null, text: string): Mention | null => {
  const [piece] = mentions?.split(text) ?? []
  return typeof piece === 'object' && piece.text === text ? piece.mention : null
}

const idsOf = (mentions: Iterable<Mention>): MentionedIds => {
  const seeds = new Set<string>()
  const sessions = new Set<string>()
  for (const { kind, id } of mentions) {
    if (kind === 'seed') seeds.add(id)
    if (kind === 'session') sessions.add(id)
  }
  return { seeds: [...seeds], sessions: [...sessions], slugs: [] }
}

/**
 * Every whole seed id and session id in a text, as a word or in an address, and every word shaped like a slug.
 * The last word of a text that is still being written may grow, so it does not count as a slug yet.
 */
export const writtenIds = (text: string, streaming: boolean): MentionedIds => ({
  ...idsOf(Array.from(text.matchAll(bareIds), bareMention)),
  slugs: [
    ...new Set(
      slugWords(text)
        .filter(({ 0: word, index }) => !streaming || index + word.length < text.length)
        .map(([word]) => word),
    ),
  ],
})

export const addressedIds = (text: string): MentionedIds =>
  idsOf(Array.from(text.matchAll(addresses), bareMention))
