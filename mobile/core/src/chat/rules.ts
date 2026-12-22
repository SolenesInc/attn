import type { ChatView } from './chat'
import type { ChatRow } from './rows'
import type { Rule } from './rows.generated'

type MadeRule = Pick<Rule, 'made_in' | 'tool'> & {
  readonly made_at: string | Date
  readonly scope: string
}

export const answerOf = ({ made_in, made_at, scope, tool }: MadeRule): string =>
  [made_in, new Date(made_at).getTime(), scope, tool].join('/')

export const patternWords = ({ tool, pattern }: Pick<Rule, 'tool' | 'pattern'>): string =>
  pattern === '' ? `every ${tool} call` : pattern

export const answersWithRules = ({
  rows,
  unfolded,
}: Pick<ChatView, 'rows' | 'unfolded'>): ReadonlyArray<string> => {
  const answers = new Set<string>()
  const read = (row: ChatRow) => {
    if (row._tag === 'call' && row.approval?.rule) answers.add(answerOf(row.approval.rule))
  }
  rows.forEach(read)
  for (const work of unfolded.values()) work.rows.forEach(read)
  return [...answers]
}
