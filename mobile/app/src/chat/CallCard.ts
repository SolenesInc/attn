import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import { callSubject, callVerb, heldBack } from 'attn-phone-core/chat/words'
import { monospace } from '../monospace'
import type { ChatPalette, H } from '../ui'
import { Icon, callIcon } from './Marks'

const tallest = 320
const tallestCommand = 114
const code = { ...monospace, fontSize: 13, lineHeight: 19 } as const

type Sign = 'added' | 'removed' | 'hunk' | 'kept'

const signOf = (line: string): Sign =>
  line.startsWith('@@')
    ? 'hunk'
    : line.startsWith('+') && !line.startsWith('+++')
      ? 'added'
      : line.startsWith('-') && !line.startsWith('---')
        ? 'removed'
        : 'kept'

const inkOf = (palette: ChatPalette, sign: Sign): string =>
  ({ added: palette.added, removed: palette.removed, hunk: palette.muted, kept: palette.text })[sign]

export const patchColor = (palette: ChatPalette, line: string): string => inkOf(palette, signOf(line))

const withoutLastBreak = (text: string): string => text.replace(/\r?\n$/, '')

const blocksOf = (patch: string) => {
  const blocks: Array<{ readonly sign: Sign; readonly lines: Array<string> }> = []
  for (const line of withoutLastBreak(patch).split('\n')) {
    const sign = signOf(line)
    const last = blocks.at(-1)
    if (last?.sign === sign) last.lines.push(line)
    else blocks.push({ sign, lines: [line] })
  }
  return blocks
}

const holdsNumbersThatParsingRounds = (text: string): boolean => /\d{16}/.test(text)

const prettyJson = (text: string): string => {
  if (!/^\s*[[{]/.test(text) || holdsNumbersThatParsingRounds(text)) return text
  try {
    return JSON.stringify(JSON.parse(text), null, 2)
  } catch {
    return text
  }
}

const Code = (h: H, color: string, text: string) =>
  h.text
    .prop('selectable', true)
    .style({ ...code, color })
    .children(text)

const Pane = (h: H, ...children: ReadonlyArray<any>) =>
  h.scroll
    .prop('testID', 'chat-output')
    .prop('nestedScrollEnabled', true)
    .style({ maxHeight: tallest, flexGrow: 0 })
    .children(
      h.scroll
        .horizontal()
        .prop('nestedScrollEnabled', true)
        .prop('contentContainerStyle', { minWidth: '100%', paddingVertical: 9 })
        .children(...children),
    )

const Printed = (h: H, color: string, text: string) =>
  Pane(h, h.view.style({ paddingHorizontal: 12 }).children(Code(h, color, withoutLastBreak(text))))

const Note = (h: H, palette: ChatPalette, text: string) =>
  h.text
    .key(text)
    .style({
      paddingHorizontal: 12,
      paddingVertical: 7,
      fontSize: 12,
      lineHeight: 17,
      color: palette.muted,
    })
    .children(text)

type Cut = { readonly truncated?: boolean } | undefined

const Kept = (h: H, palette: ChatPalette, cut: Cut, part: 'start' | 'end', what: string) =>
  cut?.truncated === true ? Note(h, palette, `Only the ${part} of ${what} is shown.`) : null

const Header = (
  h: H,
  palette: ChatPalette,
  { tall = false, copy }: { readonly tall?: boolean; readonly copy: any },
  ...children: ReadonlyArray<any>
) =>
  h.view
    .key('header')
    .style({
      flexDirection: 'row',
      alignItems: tall ? 'flex-start' : 'center',
      gap: 8,
      minHeight: 40,
      paddingLeft: 12,
      paddingRight: 4,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(...children, copy)

const Title = (h: H, palette: ChatPalette, text: string, cutsAt: 'head' | 'tail') =>
  h.text
    .prop('numberOfLines', 1)
    .prop('ellipsizeMode', cutsAt)
    .style({ ...monospace, flex: 1, fontSize: 13, color: palette.muted })
    .children(text)

type Copy = (text: string, label: string) => unknown

const Shell = (h: H, palette: ChatPalette, call: ChatCallRow, copy: Copy) => {
  const command = call.command?.text || callSubject(call) || call.name
  const output = call.output?.text ?? ''
  const copied = output === '' ? command : `${command}\n${output}`
  return [
    Header(
      h,
      palette,
      { tall: true, copy: copy(copied, 'Copy command and output') },
      h.scroll
        .prop('testID', 'chat-command')
        .prop('nestedScrollEnabled', true)
        .style({ flex: 1, maxHeight: tallestCommand + 18 })
        .prop('contentContainerStyle', { paddingVertical: 10 })
        .children(
          h.text
            .prop('selectable', true)
            .style({ ...code, color: palette.text })
            .children(h.text.style({ color: palette.muted }).children('$ '), command),
        ),
    ),
    Kept(h, palette, call.command, 'start', 'the command'),
    Kept(h, palette, call.output, 'end', 'the output'),
    heldBack(call)
      ? null
      : output.trim() === ''
        ? Note(h, palette, call.status === 'running' ? 'No output yet' : 'No output')
        : Printed(h, palette.muted, output),
  ]
}

const Change = (
  h: H,
  palette: ChatPalette,
  call: ChatCallRow,
  diff: NonNullable<ChatCallRow['diff']>,
  copy: Copy,
) => {
  const fills = { added: palette.addedFill, removed: palette.removedFill, hunk: undefined, kept: undefined }
  const output = call.output?.text ?? ''
  return [
    Header(
      h,
      palette,
      { copy: copy(diff.patch, 'Copy diff') },
      Icon(h, 'edit', 15, palette.muted),
      Title(h, palette, callSubject(call) || call.name, 'head'),
      Counts(h, palette, diff),
    ),
    Pane(
      h,
      h.view.style({ flexGrow: 1 }).children(
        ...blocksOf(diff.patch).map(({ sign, lines }, index) =>
          h.view
            .key(String(index))
            .style({
              paddingHorizontal: 12,
              ...(fills[sign] === undefined ? {} : { backgroundColor: fills[sign] }),
            })
            .children(Code(h, inkOf(palette, sign), lines.join('\n'))),
        ),
      ),
    ),
    Kept(h, palette, diff, 'start', 'this change'),
    output.trim() === ''
      ? null
      : h.view
          .key('output')
          .style({ borderTopWidth: 1, borderTopColor: palette.line })
          .children(Printed(h, palette.muted, output)),
    Kept(h, palette, call.output, 'start', 'the output'),
  ]
}

const FileRead = (
  h: H,
  palette: ChatPalette,
  call: ChatCallRow,
  output: NonNullable<ChatCallRow['output']>,
  copy: Copy,
) => {
  const text = withoutLastBreak(output.text)
  const first = Math.max(1, output.first_line ?? 1)
  const numbers = text.split('\n').map((_, index) => first + index)
  return [
    Header(
      h,
      palette,
      { copy: copy(output.text, 'Copy file snippet') },
      Icon(h, 'read', 15, palette.muted),
      Title(h, palette, callSubject(call) || call.name, 'head'),
    ),
    Pane(
      h,
      h.view.style({ flexDirection: 'row', gap: 12, paddingHorizontal: 12 }).children(
        h.text
          .prop('accessibilityElementsHidden', true)
          .prop('importantForAccessibility', 'no')
          .style({ ...code, color: palette.muted, textAlign: 'right' })
          .children(numbers.join('\n')),
        Code(h, palette.text, text),
      ),
    ),
    Kept(h, palette, output, 'start', 'the file'),
  ]
}

const Tool = (h: H, palette: ChatPalette, call: ChatCallRow, copy: Copy) => {
  const text = call.output === undefined ? '' : prettyJson(call.output.text)
  const title = [callVerb(call), callSubject(call)].filter(Boolean).join(' · ')
  return [
    Header(
      h,
      palette,
      { copy: text === '' ? null : copy(text, 'Copy output') },
      Icon(h, callIcon(call), 15, palette.muted),
      Title(h, palette, title, 'tail'),
    ),
    text === '' ? null : Printed(h, palette.muted, text),
    Kept(h, palette, call.output, 'start', 'the output'),
  ]
}

const partsOf = (h: H, palette: ChatPalette, call: ChatCallRow, copy: Copy) => {
  if (call.diff && call.diff.patch !== '') return Change(h, palette, call, call.diff, copy)
  if (call.kind === 'execute' && !call.server) return Shell(h, palette, call, copy)
  if (call.kind === 'read' && !call.server && call.output)
    return FileRead(h, palette, call, call.output, copy)
  return Tool(h, palette, call, copy)
}

/** The lines that an edit added and removed. */
export const Counts = (
  h: H,
  palette: ChatPalette,
  { added = 0, removed = 0 }: NonNullable<ChatCallRow['diff']>,
) =>
  h.text
    .key('change')
    .style({ ...monospace, fontSize: 12 })
    .children(
      h.text.style({ color: palette.added }).children(`+${added}`),
      h.text.style({ color: palette.removed }).children(` −${removed}`),
    )

/** An opened call: what the agent ran, read, changed or asked for, and what came of it. */
export const CallCard = (h: H, palette: ChatPalette, call: ChatCallRow, copy: Copy) =>
  h.view
    .prop('testID', 'chat-call-card')
    .style({
      marginTop: 2,
      marginBottom: 10,
      borderWidth: 1,
      borderColor: palette.line,
      borderRadius: 12,
      overflow: 'hidden',
      backgroundColor: palette.surface,
    })
    .children(...partsOf(h, palette, call, copy))
