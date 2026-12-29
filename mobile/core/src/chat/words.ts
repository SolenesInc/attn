import type { Nodes, Paragraph } from 'mdast'
import { fromMarkdown } from 'mdast-util-from-markdown'
import type { ChatAttnRow, ChatCallRow, ChatEndRow, ChatWorkRow } from './rows.generated'

export const cameFrom = ({ from }: ChatAttnRow): string => {
  switch (from.kind) {
    case 'automation':
      return `From the routine ${from.name}`
    case 'seed':
      return `From the seed ${from.name}`
    case 'ask':
      return `From the ask ${from.name}`
    default:
      return `From ${from.name}`
  }
}

const verbs: Partial<Record<ChatCallRow['kind'], { readonly running: string; readonly over: string }>> = {
  read: { running: 'Reading', over: 'Read' },
  edit: { running: 'Editing', over: 'Edited' },
  execute: { running: 'Running', over: 'Ran' },
  search: { running: 'Searching', over: 'Searched' },
  fetch: { running: 'Fetching', over: 'Fetched' },
  agent: { running: 'Starting an agent', over: 'Started an agent' },
  plan: { running: 'Planning', over: 'Planned' },
}

const held: Partial<Record<ChatCallRow['kind'], string>> = {
  read: 'Did not read',
  edit: 'Did not edit',
  execute: 'Did not run',
  search: 'Did not search',
  fetch: 'Did not fetch',
  agent: 'Did not start an agent',
  plan: 'Did not plan',
}

const asked: Partial<Record<ChatCallRow['kind'], string>> = {
  read: 'Read a file',
  edit: 'Edit a file',
  execute: 'Run a command',
  search: 'Search',
  fetch: 'Fetch a page',
  agent: 'Start an agent',
  plan: 'Plan',
}

export const heldBack = ({ approval }: ChatCallRow): boolean =>
  approval?.state === 'refused' || approval?.state === 'cancelled'

export const callVerb = (call: ChatCallRow): string => {
  if (heldBack(call)) return held[call.kind] ?? `Did not use ${call.name}`
  if (call.server) return call.server
  const verb =
    call.kind === 'edit' && call.name.toLowerCase().startsWith('write')
      ? { running: 'Writing', over: 'Wrote' }
      : verbs[call.kind]
  if (verb) return call.status === 'running' ? verb.running : verb.over
  return call.name === '' || call.name.toLowerCase() === 'other' ? 'Tool' : call.name
}

export const callSubject = (call: ChatCallRow): string =>
  (call.server ? call.summary || call.subject : call.subject || call.summary) ?? ''

const redundantVerbs = new Set([
  'read',
  'reading',
  'edit',
  'edited',
  'editing',
  'write',
  'wrote',
  'writing',
  'run',
  'ran',
  'running',
])

const redundantSummary = (summary: string, name: string, subject: string): boolean => {
  const lowerSummary = summary.toLowerCase()
  const lowerSubject = subject.toLowerCase()
  if (lowerSummary === lowerSubject) return true
  if (lowerSummary === `${name.toLowerCase()} ${lowerSubject}`) return true
  const space = lowerSummary.indexOf(' ')
  if (space !== -1) {
    const first = lowerSummary.slice(0, space)
    const rest = lowerSummary.slice(space + 1).trim()
    if (rest === lowerSubject && redundantVerbs.has(first)) return true
  }
  return false
}

export const callSaid = (call: ChatCallRow): string | undefined => {
  if (call.kind !== 'execute' || call.server) return undefined
  const subject = call.subject?.trim()
  if (!subject) return undefined
  const summary = call.summary?.trim()
  if (!summary || redundantSummary(summary, call.name, subject)) return undefined
  return summary
}

const countDelimiters = (
  line: string,
  delim: '**' | '__',
): { readonly count: number; readonly lastIndex: number } => {
  let count = 0
  let lastIndex = -1
  for (let i = 0; i < line.length;) {
    if (line[i] === '\\') {
      i += 2
      continue
    }
    if (line[i] === '`') {
      let ticks = 1
      while (line[i + ticks] === '`') ticks++
      const close = line.indexOf('`'.repeat(ticks), i + ticks)
      i = close === -1 ? i + ticks : close + ticks
      continue
    }
    if (line.startsWith(delim, i)) {
      count++
      lastIndex = i
      i += 2
      continue
    }
    i++
  }
  return { count, lastIndex }
}

const stripLeadingBlankLines = (text: string): string => text.replace(/^(?:[ \t]*\r?\n)+/, '').trimEnd()

const closeStreamingHeading = (source: string): { readonly source: string; readonly openerOnly: boolean } => {
  const breakAt = source.lastIndexOf('\n')
  const prefix = breakAt === -1 ? '' : source.slice(0, breakAt + 1)
  const tail = source.slice(breakAt + 1)
  const match = /^( {0,3})(\*\*|__)/.exec(tail)
  if (!match) return { source, openerOnly: false }
  const delim = match[2] as '**' | '__'
  const { count, lastIndex } = countDelimiters(tail, delim)
  if (count % 2 === 0) return { source, openerOnly: false }
  const char = delim[0]!
  const beforeLast = tail.slice(0, lastIndex)
  let inner = tail.slice(lastIndex + 2).trimEnd()
  if (
    inner.length > 1 &&
    inner.endsWith(char) &&
    !inner.endsWith(`\\${char}`) &&
    !(char === '*' && /(^|\s)\*[^*\s]/.test(inner.slice(0, -1)))
  )
    inner = inner.slice(0, -1).trimEnd()
  if (inner === '') {
    const remaining = (prefix + beforeLast).trimEnd()
    return remaining === '' ? { source: '', openerOnly: true } : { source: remaining, openerOnly: false }
  }
  return { source: `${prefix}${beforeLast}${delim}${inner}${delim}`, openerOnly: false }
}

const isHeadingOnlyParagraph = (paragraph: Paragraph): boolean => {
  let hasStrong = false
  for (const child of paragraph.children) {
    if (child.type === 'strong') hasStrong = true
    else if (child.type === 'break') continue
    else if (child.type === 'text' && child.value.trim() === '') continue
    else return false
  }
  return hasStrong
}

export const isHeadingOnlyThought = (text: string, streaming = false): boolean => {
  if (text.trim() === '') return false
  const source = stripLeadingBlankLines(text)
  const normalized = streaming ? closeStreamingHeading(source) : { source, openerOnly: false }
  if (normalized.openerOnly) return true
  if (normalized.source === '') return false
  const root = fromMarkdown(normalized.source)
  if (root.children.length === 0) return false
  return root.children.every((node) =>
    node.type === 'heading' ? true : node.type === 'paragraph' && isHeadingOnlyParagraph(node),
  )
}

const inlinePlain = (node: Nodes): string => {
  if (node.type === 'break') return ' '
  if (node.type === 'image' || node.type === 'imageReference') return node.alt ?? ''
  if ('value' in node) return node.value.replace(/\r?\n/g, ' ')
  if ('children' in node) return node.children.map(inlinePlain).join('')
  return ''
}

const leafBlocks = (nodes: ReadonlyArray<Nodes>): ReadonlyArray<string> => {
  const blocks: Array<string> = []
  for (const node of nodes) {
    if (node.type === 'blockquote' || node.type === 'list' || node.type === 'listItem') {
      blocks.push(...leafBlocks(node.children))
      continue
    }
    if (node.type === 'thematicBreak' || node.type === 'definition') continue
    const plain = inlinePlain(node).replace(/\s+/g, ' ').trim()
    if (plain !== '') blocks.push(plain)
  }
  return blocks
}

export const thoughtPreview = (
  text: string,
  mode: 'first' | 'latest' = 'first',
  streaming = false,
): string => {
  if (text.trim() === '') return ''
  const source = stripLeadingBlankLines(text)
  const normalized = streaming ? closeStreamingHeading(source) : { source, openerOnly: false }
  if (normalized.openerOnly || normalized.source === '') return ''
  const blocks = leafBlocks(fromMarkdown(normalized.source).children)
  if (blocks.length === 0) return normalized.source.replace(/\s+/g, ' ').trim()
  if (mode === 'latest') return blocks.at(-1)!
  return blocks.length > 1 ? `${blocks[0]!} …` : blocks[0]!
}

export const waitingFor = (call: ChatCallRow): string =>
  call.server ? `Use ${call.server}` : (asked[call.kind] ?? `Use ${call.name}`)

export const answered = ({ approval }: ChatCallRow): string | undefined => {
  switch (approval?.state) {
    case 'allowed':
      switch (approval.choice) {
        case 'session':
          return 'You allowed it for this session'
        case 'always':
          return 'You allowed it always'
        default:
          return approval.choice === undefined && approval.rule
            ? 'Allowed by your rule'
            : 'You allowed it once'
      }
    case 'refused':
      return 'You refused it'
    case 'cancelled':
      return 'Not answered: the run stopped'
    default:
      return undefined
  }
}

const inSeconds = (seconds: number): string =>
  seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`

export const took = (ms: number): string =>
  ms < 1000 ? `${Math.round(ms)}ms` : inSeconds(Math.round(ms / 1000))

export const elapsed = (ms: number): string => inSeconds(Math.max(0, Math.floor(ms / 1000)))

export const grouped = (n: number): string => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

export const countedFiles = (n: number): string => `${grouped(n)} ${n === 1 ? 'file' : 'files'}`

export const countedMessages = (n: number): string => `${grouped(n)} ${n === 1 ? 'message' : 'messages'}`

export const counted = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`

export const workDone = (works: ReadonlyArray<Pick<ChatWorkRow, 'calls' | 'files'>>): string => {
  const count = (kind: ChatCallRow['kind']) => works.reduce((sum, work) => sum + (work.calls[kind] ?? 0), 0)
  const files = works.reduce((sum, work) => sum + work.files, 0)
  const edits = count('edit')
  const others = count('plan') + count('other')
  return [
    edits > 0 &&
      [counted(edits, 'edit', 'edits'), files > 0 && `in ${counted(files, 'file', 'files')}`]
        .filter(Boolean)
        .join(' '),
    count('execute') > 0 && `ran ${counted(count('execute'), 'command', 'commands')}`,
    count('agent') > 0 && `started ${counted(count('agent'), 'agent', 'agents')}`,
    others > 0 && counted(others, 'other call', 'other calls'),
    count('read') > 0 && `read ${counted(count('read'), 'file', 'files')}`,
    count('search') > 0 && counted(count('search'), 'search', 'searches'),
    count('fetch') > 0 && `fetched ${counted(count('fetch'), 'page', 'pages')}`,
  ]
    .filter(Boolean)
    .join(' · ')
}

export const workedFor = (ms: number | undefined): string =>
  ms === undefined ? 'Worked' : `Worked for ${took(ms)}`

export const tokensShort = (tokens: number): string =>
  tokens >= 1_000_000 ? `${Number((tokens / 1_000_000).toFixed(1))}m` : `${Math.round(tokens / 1000)}k`

export const clockTime = (at: number): string =>
  new Date(at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })

const weekdays = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']
const months = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
]

export const sameDay = (one: number, other: number): boolean =>
  new Date(one).toDateString() === new Date(other).toDateString()

export const dayName = (at: number, now: number): string => {
  if (sameDay(at, now)) return 'Today'
  const day = new Date(at)
  const year = day.getFullYear() === new Date(now).getFullYear() ? '' : `, ${day.getFullYear()}`
  return `${weekdays[day.getDay()]}, ${months[day.getMonth()]} ${day.getDate()}${year}`
}

/** The limit that stopped a run. A home before api 45 names it beside the failure's reason. */
const limitOf = ({ failure, reason, rateLimit }: ChatEndRow) => {
  if (failure === undefined) return reason === 'rate_limited' ? rateLimit : undefined
  return failure.kind === 'rate_limited' ? { name: failure.limit, resetsAt: failure.resets_at } : undefined
}

const limitReset = (end: ChatEndRow, now: number): string | undefined => {
  const limit = limitOf(end)
  if (limit === undefined) return undefined
  const name = limit.name || 'Usage limit'
  if (limit.resetsAt === undefined) return `${name} reached`
  const at = limit.resetsAt * 1000
  const when = sameDay(at, now) ? clockTime(at) : `${dayName(at, now)}, ${clockTime(at)}`
  return `${name} resets at ${when}`
}

/** The harness a chat runs on now, and in a bot chat, the bot's name. */
export type Agent = { readonly id: string; readonly name: string; readonly bot?: string }

const endedAs = ({ outcome, notStarted, harness = '' }: ChatEndRow, now: Agent): string => {
  if (outcome === 'interrupted') return 'Stopped before it answered'
  return notStarted
    ? `${now.bot ?? (harness === now.id ? now.name : harness)} did not start`
    : 'The run failed'
}

/** Why a run ended without an answer: its limit, or else the sentence of its failure. */
const endedFor = ({ failure, message }: ChatEndRow, reset: string | undefined): string | undefined =>
  failure === undefined
    ? [message, reset].filter(Boolean).join(' · ')
    : (reset ?? (failure.kind === 'not_started' ? undefined : failure.text))

export const endedWithout = (end: ChatEndRow, agent: Agent, now: number): string =>
  [endedAs(end, agent), endedFor(end, limitReset(end, now))].filter(Boolean).join(': ')

/** The words of a message, split where they name one of its `count` pictures outside code, as `[Picture 2]`. */
export const pictureNames = (
  text: string,
  count: number,
): ReadonlyArray<string | { readonly at: number; readonly label: string }> =>
  text
    .split(/(`[^`]*`|\[Picture [1-9]\d*\](?!\())/)
    .filter((piece) => piece !== '')
    .map((piece) => {
      const number = Number(/^\[Picture ([1-9]\d*)\]$/.exec(piece)?.[1] ?? 0)
      return number >= 1 && number <= count ? { at: number - 1, label: `Picture ${number}` } : piece
    })
