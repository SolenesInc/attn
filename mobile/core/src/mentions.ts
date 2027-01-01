import { ID_ALPHABET, ID_BODY_LEN, SESSION_SHORT_ID_PREFIX } from './goValues.generated'

export type Mention = { readonly kind: 'seed' | 'session' | 'bot'; readonly id: string }

/** A seed by its id or a session by its full id: what a person can copy the short id of. */
export type Target = Mention & { readonly kind: 'seed' | 'session' }

export type MentionPiece = string | { readonly mention: Mention; readonly text: string }

export interface MentionIndex {
  readonly split: (text: string) => ReadonlyArray<MentionPiece>
}

/** What the home has said the words of a text name. */
export type Named = {
  readonly seed: (slug: string) => string | null
  readonly session: (ref: string) => string | null
}

/**
 * The seeds and sessions a text names by id, its words that may be a seed's slug, and the short forms of session
 * ids it writes. The phone may have to ask the home about each.
 */
export type MentionedIds = {
  readonly seeds: ReadonlyArray<string>
  readonly sessions: ReadonlyArray<string>
  readonly slugs: ReadonlyArray<string>
  readonly refs: ReadonlyArray<string>
}

export const noIds: MentionedIds = { seeds: [], sessions: [], slugs: [], refs: [] }

const body = `[${ID_ALPHABET}]{${ID_BODY_LEN}}`
const seedId = `s-${body}`
const sessionId = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
const sessionRef = `${SESSION_SHORT_ID_PREFIX}${body}|[0-9a-f]{8}`

const address = /^attn:\/\/(seed|session|bot)\/([A-Za-z0-9-]+)$/

const localAddress = new RegExp(`^http://attn\\.localhost/#(?:(seed)/(${seedId})|(session)/(${sessionId}))$`)

const wordEnds = '(?![A-Za-z0-9_])'

const bareWords = new RegExp(
  `(?<![A-Za-z0-9_])(?:(${seedId})|(${sessionId})|(${sessionRef}))${wordEnds}`,
  'g',
)

const onlyHex = /^[0-9a-f]{8}$/

const slugShaped = /(?<![A-Za-z0-9_-])[a-z0-9]+(?:-[a-z0-9]+)+(?![A-Za-z0-9_-])/g

/** The seed, session or bot that a link's address names, in the form of a chat or of a terminal. */
export const mentionOf = (href: string): Mention | null => {
  const match = address.exec(href)
  if (match) return { kind: match[1] as Mention['kind'], id: match[2]! }
  const local = localAddress.exec(href)
  if (!local) return null
  return local[1] === undefined ? { kind: 'session', id: local[4]! } : { kind: 'seed', id: local[2]! }
}

export const isTarget = (mention: Mention): mention is Target => mention.kind !== 'bot'

const sessionIdShape = new RegExp(`^${sessionId}$`)
const seedIdShape = new RegExp(`^${seedId}$`)
const sessionRefShape = new RegExp(`^(?:${sessionRef})$`)
const digitBits = 5

/** What copying a seed or a session puts on the clipboard, the twin of `short` in `cli/protocol/src/session_id.rs`. */
export const shortId = ({ kind, id }: Target): string | null => {
  if (kind === 'seed') return seedIdShape.test(id) ? id : null
  if (!sessionIdShape.test(id)) return null
  const key = Number.parseInt(id.slice(0, 8), 16) >>> (32 - digitBits * ID_BODY_LEN)
  const digits = Array.from(
    { length: ID_BODY_LEN },
    (_, at) => ID_ALPHABET[(key >>> ((ID_BODY_LEN - 1 - at) * digitBits)) % ID_ALPHABET.length],
  )
  return SESSION_SHORT_ID_PREFIX + digits.join('')
}

/** Whether a ref is eight hex digits, which any commit may be too. */
export const isHexRef = (ref: string): boolean => onlyHex.test(ref)

/** What a word that `writtenIds` or `wordsAt` found may be. */
export const wordKind = (word: string): 'seed' | 'session' | 'ref' | 'slug' =>
  seedIdShape.test(word)
    ? 'seed'
    : sessionIdShape.test(word)
      ? 'session'
      : sessionRefShape.test(word)
        ? 'ref'
        : 'slug'

const slugWords = (text: string) =>
  Array.from(text.matchAll(slugShaped)).filter(([word]) => wordKind(word) === 'slug')

/**
 * Finds each whole seed id and session id that a text writes as a word, and each word that the home has said names
 * one: a seed's slug, or the short form of a session id. A word that is no seed's slug gives way to the ids inside it.
 */
export const wordIndex = (named: Named): MentionIndex => ({
  split: (text) => {
    const found = new Map<number, { readonly mention: Mention; readonly text: string }>()
    for (const match of text.matchAll(bareWords)) {
      const [word, seed, session, ref] = match
      const id = session ?? (ref === undefined ? undefined : (named.session(ref) ?? undefined))
      if (seed !== undefined) found.set(match.index, { mention: { kind: 'seed', id: seed }, text: word })
      else if (id !== undefined) found.set(match.index, { mention: { kind: 'session', id }, text: word })
    }
    for (const { 0: slug, index } of slugWords(text)) {
      const id = named.seed(slug)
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

/**
 * Every whole seed id and session id in a text, as a word or in an address, every word shaped like a slug and every
 * short form of a session id. The last word of a text that is still being written may grow, so it does not count yet.
 */
export const writtenIds = (text: string, streaming: boolean): MentionedIds => {
  const seeds = new Set<string>()
  const sessions = new Set<string>()
  const refs = new Set<string>()
  const isWhole = ({ 0: word, index }: RegExpMatchArray) =>
    !streaming || (index ?? 0) + word.length < text.length
  for (const match of text.matchAll(bareWords)) {
    const [, seed, session, ref] = match
    if (seed !== undefined) seeds.add(seed)
    else if (session !== undefined) sessions.add(session)
    else if (ref !== undefined && isWhole(match)) refs.add(ref)
  }
  const slugs = new Set(
    slugWords(text)
      .filter(isWhole)
      .map(([word]) => word),
  )
  return { seeds: [...seeds], sessions: [...sessions], slugs: [...slugs], refs: [...refs] }
}

export const joinedIds = (all: ReadonlyArray<MentionedIds>): MentionedIds => {
  const [only] = all
  if (only !== undefined && all.length === 1) return only
  const joined = (kind: keyof MentionedIds) => [...new Set(all.flatMap((ids) => ids[kind]))]
  return {
    seeds: joined('seeds'),
    sessions: joined('sessions'),
    slugs: joined('slugs'),
    refs: joined('refs'),
  }
}

/** The words at a place in a text that may name a seed or a session, the one that wins first. */
export const wordsAt = (
  text: string,
  at: number,
): ReadonlyArray<{ readonly word: string; readonly at: number }> =>
  [...slugWords(text), ...text.matchAll(bareWords)]
    .filter(({ 0: word, index }) => at >= index && at < index + word.length)
    .map(({ 0: word, index }) => ({ word, at: index }))

/** A word of a text that may name a seed or a session, with what it may mean, the one that wins first. */
export type NamingWord = { readonly text: string; readonly words: ReadonlyArray<string> }

/** A text cut at the words that may name a seed or a session. */
export const namingWords = (text: string): ReadonlyArray<string | NamingWord> => {
  const found = [...slugWords(text), ...text.matchAll(bareWords)].sort(
    (a, b) => a.index - b.index || b[0].length - a[0].length,
  )
  const pieces: Array<string | NamingWord> = []
  let last = 0
  for (const { 0: word, index } of found) {
    if (index < last) continue
    if (index > last) pieces.push(text.slice(last, index))
    last = index + word.length
    const end = last
    const inside = found.filter((other) => other.index >= index && other.index + other[0].length <= end)
    pieces.push({ text: word, words: inside.map(([each]) => each) })
  }
  if (last < text.length) pieces.push(text.slice(last))
  return pieces
}
