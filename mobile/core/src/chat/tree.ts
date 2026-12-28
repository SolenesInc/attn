import { entryIn, isRecord, readJson } from './rows'

/** A message of the user that began a run, with all that follows it up to the next such message. */
export type TreePlace = {
  readonly entry: number
  /** The place it follows, 0 for the start of the chat. */
  readonly after: number
  readonly said: string
  readonly pictures: number
  readonly added: number
  readonly removed: number
  readonly goesOn: boolean
  readonly whyNot: string
}

/** The branch with the newest message is the straight line, and the others stand indented before it goes on. */
export type TreeRow = { readonly place: TreePlace; readonly depth: number }

export type ChatTree = {
  readonly places: ReadonlyMap<number, TreePlace>
  readonly rows: ReadonlyArray<TreeRow>
  readonly rowOf: ReadonlyMap<number, number>
  readonly followed: ReadonlyMap<number, ReadonlyArray<number>>
  /** The newest message at or after each place, which ends a branch. */
  readonly newest: ReadonlyMap<number, number>
  /** The places that do not follow the place where the chat was before. */
  readonly departed: ReadonlySet<number>
  /** The nearest place on the way back that stands deeper than the one it follows. */
  readonly turns: ReadonlyMap<number, number>
}

const count = (value: unknown): number => (typeof value === 'number' ? value : 0)

const placeIn = (value: unknown): TreePlace => {
  if (!isRecord(value)) throw new Error('a place of a chat is malformed')
  const entry = entryIn(value['entry'])
  const after = entryIn(value['after'])
  const { said, why_not: whyNot } = value
  if (entry === undefined || after === undefined || typeof said !== 'string')
    throw new Error('a place of a chat is malformed')
  return {
    entry,
    after,
    said,
    pictures: count(value['pictures']),
    added: count(value['added']),
    removed: count(value['removed']),
    goesOn: value['goes_on'] === true,
    whyNot: typeof whyNot === 'string' ? whyNot : '',
  }
}

export const treeOf = (listed: ReadonlyArray<TreePlace>): ChatTree => {
  const places = new Map(listed.map((place) => [place.entry, place]))
  const followed = new Map<number, Array<number>>()
  const newest = new Map<number, number>()
  for (const { entry, after } of listed) {
    const others = followed.get(after)
    if (others) others.push(entry)
    else followed.set(after, [entry])
  }
  for (const { entry, after } of [...listed].reverse()) {
    newest.set(entry, Math.max(entry, newest.get(entry) ?? 0))
    newest.set(after, Math.max(newest.get(after) ?? 0, newest.get(entry)!))
  }
  const departed = new Set(
    listed.filter(({ after }, at) => after !== (listed[at - 1]?.entry ?? 0)).map(({ entry }) => entry),
  )
  const rows: Array<TreeRow> = []
  const rowOf = new Map<number, number>()
  const turns = new Map<number, number>()
  const left: Array<{ readonly entry: number; readonly depth: number }> = []
  const follow = (after: number, depth: number) => {
    const next = followed.get(after) ?? []
    const straight = next.find((entry) => newest.get(entry) === newest.get(after))
    if (straight !== undefined) left.push({ entry: straight, depth })
    for (const entry of [...next].reverse()) if (entry !== straight) left.push({ entry, depth: depth + 1 })
  }
  follow(0, 0)
  for (let next = left.pop(); next; next = left.pop()) {
    const { entry, depth } = next
    const place = places.get(entry)!
    const before = rowOf.get(place.after)
    if (before !== undefined && rows[before]!.depth !== depth) turns.set(entry, entry)
    else if (turns.has(place.after)) turns.set(entry, turns.get(place.after)!)
    rowOf.set(entry, rows.length)
    rows.push({ place, depth })
    follow(entry, depth)
  }
  return { places, rows, rowOf, followed, newest, departed, turns }
}

export const readTree = (deflated: Uint8Array): ChatTree => {
  const tree = readJson(deflated)
  if (!isRecord(tree) || !Array.isArray(tree['places'])) throw new Error('the tree of a chat is malformed')
  return treeOf(tree['places'].map(placeIn))
}

/** The places from the start of the chat to that one. */
export type Way = ReadonlySet<number>

export const wayBack = ({ places }: ChatTree, to: number): Way => {
  const way = new Set<number>()
  for (let place = places.get(to); place; place = places.get(place.after)) way.add(place.entry)
  return way
}

/** How many messages of the way to `latest` the agent forgets when the chat goes on from `from`. */
export const forgottenFrom = (tree: ChatTree, latest: number, from: number): number => {
  const stays = wayBack(tree, from)
  return [...wayBack(tree, latest)].filter((entry) => !stays.has(entry)).length
}

/** Whether a message can take the place of that one, which goes on from the place before it. */
export const takesVersions = ({ places }: ChatTree, entry: number): boolean => {
  const place = places.get(entry)
  return place !== undefined && (place.after === 0 || places.get(place.after)?.goesOn === true)
}

/** A line in one row of the tree. One that turns comes down the column of `depth` and ends at the row's own mark. */
export type TreeLine = {
  readonly depth: number
  readonly part: 'above' | 'below' | 'through' | 'turns'
  readonly onWay: boolean
}

/** The lines in a row, those on the way last, to be drawn over the others. */
export const linesAt = (tree: ChatTree, way: Way, at: number): ReadonlyArray<TreeLine> => {
  const { place, depth } = tree.rows[at]!
  const { entry, after } = place
  const lines: Array<TreeLine> = []
  const wayOnBelow = (from: number) =>
    way.has(from) &&
    (tree.followed.get(from) ?? []).some((next) => way.has(next) && tree.rowOf.get(next)! > at)
  for (let turn = tree.turns.get(entry); turn !== undefined;) {
    const from = tree.places.get(turn)!.after
    lines.push({ depth: tree.rows[tree.rowOf.get(from)!]!.depth, part: 'through', onWay: wayOnBelow(from) })
    turn = tree.turns.get(from)
  }
  if (after !== 0) {
    const turns = tree.turns.get(entry) === entry
    lines.push({ depth: turns ? depth - 1 : depth, part: turns ? 'turns' : 'above', onWay: way.has(entry) })
  }
  if (tree.followed.has(entry)) lines.push({ depth, part: 'below', onWay: wayOnBelow(entry) })
  return [...lines.filter(({ onWay }) => !onWay), ...lines.filter(({ onWay }) => onWay)]
}
