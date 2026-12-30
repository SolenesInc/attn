import type { ModuleData } from './moduleCards'

/** The built-in module that is the Board. */
export const boardModule = 'draw'
/** The names under which the Board keeps what `boardsIn` reads. */
export const boardData = ['boards', 'last']

export type Board = {
  readonly id: string
  readonly name: string
  /** When it was last opened, or made when attn does not know that it was opened since. */
  readonly usedAt: number | null
}

const field = (value: unknown, name: string): unknown =>
  typeof value === 'object' && value !== null ? (value as Readonly<Record<string, unknown>>)[name] : undefined

const text = (value: unknown) => (typeof value === 'string' ? value : '')

/** The boards of a profile in the order of the computer's list: the one opened last, then the others by last use. */
export const boardsIn = ({ boards = {}, last = {} }: ModuleData): ReadonlyArray<Board> =>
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
    .map(({ id, name, usedAt }) => ({ id, name, usedAt }))
