export type Mention = { readonly kind: 'seed' | 'session' | 'bot'; readonly id: string }

export type MentionPiece = string | { readonly mention: Mention; readonly text: string }

export interface MentionIndex {
  readonly split: (text: string) => ReadonlyArray<MentionPiece>
}

/** The seeds and sessions a text names, whose state the phone may have to ask the home about. */
export type MentionedIds = { readonly seeds: ReadonlyArray<string>; readonly sessions: ReadonlyArray<string> }

const address = /^attn:\/\/(seed|session|bot)\/([A-Za-z0-9-]+)$/

// A seed id never holds i, l, o or u: `Alphabet` in internal/shortid.
const wholeId =
  '(?:(s-[0-9a-hjkmnp-tv-z]{6})|([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}))(?![A-Za-z0-9_])'

const bareIds = new RegExp(`(?<![A-Za-z0-9_])${wholeId}`, 'g')

const addresses = new RegExp(`(?<=attn://(?:seed|session)/)${wholeId}`, 'g')

export const mentionOf = (href: string): Mention | null => {
  const match = address.exec(href)
  return match ? { kind: match[1] as Mention['kind'], id: match[2]! } : null
}

const bareMention = (match: RegExpMatchArray): Mention =>
  match[1] === undefined ? { kind: 'session', id: match[2]! } : { kind: 'seed', id: match[1] }

/** Finds each whole seed id and session id that a text writes as a word. */
export const idIndex: MentionIndex = {
  split: (text) => {
    const pieces: Array<MentionPiece> = []
    let last = 0
    for (const match of text.matchAll(bareIds)) {
      if (match.index > last) pieces.push(text.slice(last, match.index))
      pieces.push({ mention: bareMention(match), text: match[0] })
      last = match.index + match[0].length
    }
    if (last < text.length) pieces.push(text.slice(last))
    return pieces
  },
}

/** The mention whose id is the whole of a text, as an agent writes it in inline code. */
export const mentionOfWhole = (mentions: MentionIndex | null, text: string): Mention | null => {
  const [piece] = mentions?.split(text) ?? []
  return typeof piece === 'object' && piece.mention.id === text ? piece.mention : null
}

const idsOf = (mentions: Iterable<Mention>): MentionedIds => {
  const seeds = new Set<string>()
  const sessions = new Set<string>()
  for (const { kind, id } of mentions) {
    if (kind === 'seed') seeds.add(id)
    if (kind === 'session') sessions.add(id)
  }
  return { seeds: [...seeds], sessions: [...sessions] }
}

/** Every whole seed id and session id in a text, as a word or in an address. */
export const writtenIds = (text: string): MentionedIds =>
  idsOf(Array.from(text.matchAll(bareIds), bareMention))

export const addressedIds = (text: string): MentionedIds =>
  idsOf(Array.from(text.matchAll(addresses), bareMention))
