import type { Keeps } from './keptWrites'
import type { ModuleData } from './moduleCards'

/** The built-in module that is the Board. */
export const boardModule = 'draw'
/** The names under which the Board keeps what `boardsIn` reads. */
export const boardData = ['boards', 'last', 'pages']

export type Board = {
  readonly id: string
  readonly name: string
  /** When it was last opened, or made when attn does not know that it was opened since. */
  readonly usedAt: number | null
  /** The ids of its pages. The first page has the board's own id. */
  readonly pages: ReadonlyArray<string>
  readonly isLast: boolean
}

const days = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** The name of a board that a person starts without naming it, such as `Wed 30 Dec, 21:45`. */
export const boardNameAt = (at: Date) => {
  const time = [at.getHours(), at.getMinutes()].map((part) => String(part).padStart(2, '0')).join(':')
  return `${days[at.getDay()]} ${at.getDate()} ${months[at.getMonth()]}, ${time}`
}

const field = (value: unknown, name: string): unknown =>
  typeof value === 'object' && value !== null ? (value as Readonly<Record<string, unknown>>)[name] : undefined

const text = (value: unknown) => (typeof value === 'string' ? value : '')

/** The boards of a profile in the order of the computer's list: the one opened last, then the others by last use. */
export const boardsIn = ({ boards = {}, last = {}, pages = {} }: ModuleData): ReadonlyArray<Board> =>
  Object.entries(boards)
    .map(([id, board]) => {
      const used = text(field(last['opened'], id)) || text(field(board, 'made'))
      const at = Date.parse(used)
      return { id, name: text(field(board, 'name')) || id, used, usedAt: Number.isNaN(at) ? null : at }
    })
    .sort((a, b) => {
      const latest = Number(b.id === last['board']) - Number(a.id === last['board'])
      if (latest !== 0) return latest
      return a.used === b.used ? (a.id < b.id ? -1 : 1) : a.used < b.used ? 1 : -1
    })
    .map(({ id, name, usedAt }) => {
      const added = Object.keys((pages[id] ?? {}) as object).filter((page) => page !== id)
      return { id, name, usedAt, pages: [id, ...added], isLast: id === last['board'] }
    })

/**
 * Where the Board keeps `board` and all that belongs to it, in the order to remove it: the board itself goes first, so
 * that every list and screen loses it at once.
 */
export const pathsOf = ({ id, pages, isLast }: Board): ReadonlyArray<ReadonlyArray<string>> => [
  ['boards', id],
  ...pages.map((page) => ['items', page]),
  ['pages', id],
  ['last', 'opened', id],
  ['last', 'pages', id],
  ...(isLast ? [['last', 'board']] : []),
]

const isWhenLastOpened = ([name, , field]: ReadonlyArray<string>) => name === 'boards' && field === 'used'

/**
 * What a phone keeps of the Board until the home has it: what a person draws, and the page and the board that it is on.
 * The first page of a board has the board's id, and the others start with it and a slash. The deletion of a board, of
 * a page, or of all that is on it, is never kept: it cannot be undone, so it must not happen later than the person sees it.
 */
export const boardKeeps: Keeps = {
  names: ['boards', 'pages', 'items'],
  atOnce: (path, value) =>
    (value === undefined && (path.length === 2 || path[0] === 'pages')) || isWhenLastOpened(path),
  needs: ([name, on = '', id = '']) => {
    const board = on.split('/')[0]!
    if (name === 'boards') return id === '' ? [] : [['boards', on]]
    if (name === 'pages' || board === on) return [['boards', board]]
    return [
      ['boards', board],
      ['pages', board, on],
    ]
  },
  wants: ([name, on = '']) => (name === 'items' ? ['items', on] : null),
}

/** The person's own words in a message from the Board, which adds what the agent is to know of the board after them. */
export const wordsIn = (message: string) => message.split('\n\nFrom the board "')[0]!.trim()
