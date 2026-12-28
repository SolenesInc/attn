import { Pressable } from '@effect/ui-native/kit'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { departureOf, nameOf, restoresFiles, type ChangedFiles, type Look } from 'attn-phone-core/chat/look'
import type { ChatUserRow } from 'attn-phone-core/chat/rows.generated'
import { forgottenFrom, takesVersions, type ChatTree } from 'attn-phone-core/chat/tree'
import { countedFiles, countedMessages } from 'attn-phone-core/chat/words'
import { AppMessage, type OpenSession } from '../model'
import type { ChatPalette, H } from '../ui'
import { Icon, Spinner, type ChatIcon } from './Marks'

// The sizes of the panel in play.html on s-t0xqm1, at 390 px, with every target at least 44 tall.
const target = 44
const buttonHeight = 36
const titleWords = 34
const pressedStyle = { opacity: 0.6 }

const notInGit = "this chat's folder is not in a git repository"

const shortened = (text: string, length: number) =>
  text.length > length ? `${text.slice(0, length).trimEnd()}…` : text

const strong = (h: H, palette: ChatPalette, text: string) =>
  h.text.key('strong').style({ fontWeight: '600', color: palette.text }).children(text)

export const WordButton = (
  h: H,
  look: {
    readonly color: string
    readonly fill?: string
    readonly disabled?: boolean
    readonly said?: string
  },
  label: string,
  onPress: AppMessage | (() => AppMessage),
) => {
  const { color, fill, disabled = false } = look
  return Pressable(h, {
    onPress,
    props: { disabled, pressedStyle, hitSlop: { top: 4, bottom: 4, left: 0, right: 0 } },
  })
    .key(label)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', look.said ?? label)
    .prop('accessibilityState', { disabled })
    .style({
      height: buttonHeight,
      justifyContent: 'center',
      flexShrink: 0,
      borderRadius: 8,
      paddingHorizontal: fill === undefined ? 8 : 12,
      opacity: disabled ? 0.5 : 1,
      ...(fill === undefined ? {} : { backgroundColor: fill }),
    })
    .children(h.text.style({ fontSize: 14, fontWeight: '500', color }).children(label))
}

const PanelLine = (h: H, key: string, ...children: ReadonlyArray<any>) =>
  h.view
    .key(key)
    .prop('testID', `chat-place-${key}`)
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 4,
      minHeight: target,
      paddingLeft: 14,
      paddingRight: 8,
    })
    .children(...children)

const lineText = (h: H, palette: ChatPalette) =>
  h.text.key('text').prop('numberOfLines', 1).style({ fontSize: 15, lineHeight: 20, color: palette.muted })

const Fill = (h: H) => h.view.key('fill').style({ flex: 1 })

/** The files as the subject of a sentence, and its verb in the right number. */
export const filesMove = ({ files }: Pick<ChangedFiles, 'files'>, one: string, many: string) =>
  files.length === 1
    ? { subject: nameOf(files[0]!), verb: one }
    : { subject: countedFiles(files.length), verb: many }

export const filesTitle = (files: Pick<ChangedFiles, 'files'>, restores: boolean) =>
  restores
    ? filesMove(files, 'goes back to this point', 'go back to this point')
    : filesMove(files, 'stays as it is now', 'stay as they are now')

const FilesLine = (h: H, palette: ChatPalette, open: OpenSession, look: Look) => {
  const { files } = look
  if (files?._tag === 'Stay')
    return files.why === notInGit
      ? null
      : PanelLine(
          h,
          'files',
          lineText(h, palette)
            .prop('numberOfLines', 2)
            .style({ flex: 1 })
            .children(`Files stay: ${files.why}`),
        )
  if (files?._tag !== 'Differ' || files.files.length === 0) return null
  const restores = restoresFiles(look)
  const { subject, verb } = filesTitle(files, restores)
  return PanelLine(
    h,
    'files',
    Pressable(h, { onPress: AppMessage.PressedShowFiles(), props: { pressedStyle } })
      .key('show')
      .prop('accessible', true)
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', `${subject} ${verb}. Show the changes`)
      .style({ flex: 1, minHeight: target, justifyContent: 'center' })
      .children(lineText(h, palette).children(strong(h, palette, subject), ` ${verb}`)),
    WordButton(
      h,
      { color: palette.text, fill: palette.sunken, said: restores ? 'Keep current files' : 'Restore files' },
      restores ? 'Keep current' : 'Restore',
      AppMessage.PressedRestore(open),
    ),
  )
}

const SummaryLine = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  { summary }: Look,
  forgotten: number,
  { works, writesNotes }: { readonly works: boolean; readonly writesNotes: boolean },
) => {
  if (forgotten === 0) return null
  if (summary?._tag === 'Coming')
    return PanelLine(
      h,
      'summary',
      Spinner(h, palette, 12),
      lineText(h, palette)
        .prop('accessibilityLiveRegion', 'polite')
        .style({ flexShrink: 1, marginLeft: 4 })
        .children(`Summarizing ${countedMessages(forgotten)}…`),
      Fill(h),
      WordButton(
        h,
        { color: palette.text, fill: palette.sunken, said: 'Cancel the summary' },
        'Cancel',
        AppMessage.PressedRemoveSummary(open),
      ),
    )
  if (summary?._tag === 'Written')
    return PanelLine(
      h,
      'summary',
      lineText(h, palette)
        .style({ flex: 1 })
        .children(strong(h, palette, 'Summary:'), ` ${summary.text.trim().replace(/\s+/g, ' ')}`),
      WordButton(
        h,
        { color: palette.text, fill: palette.sunken, said: 'Edit the summary' },
        'Edit',
        AppMessage.PressedShowSummary(),
      ),
    )
  return PanelLine(
    h,
    'summary',
    summary?._tag === 'Failed'
      ? lineText(h, palette)
          .prop('accessibilityRole', 'alert')
          .prop('numberOfLines', 2)
          .style({ flex: 1, color: palette.error })
          .children(`No summary: ${summary.why}`)
      : lineText(h, palette)
          .style({ flex: 1 })
          .children('The agent forgets ', strong(h, palette, countedMessages(forgotten))),
    writesNotes
      ? WordButton(h, { color: palette.text, fill: palette.sunken, disabled: works }, 'Summarize', () =>
          AppMessage.PressedSummarize({ ...open, requestId: crypto.randomUUID() }),
        )
      : null,
  )
}

export type Standing = {
  readonly look: Look
  readonly goesOn: boolean
  readonly whyNot: string
  readonly forgotten: number
  readonly title: string
}

export const standingAt = (look: Look, latest: number, tree: ChatTree | undefined): Standing => {
  const place = tree?.places.get(look.place)
  const goesOn = place?.goesOn ?? true
  return {
    look,
    goesOn,
    whyNot: place?.whyNot ?? '',
    forgotten: tree ? forgottenFrom(tree, latest, look.place) : 0,
    title: !goesOn
      ? 'Can’t go on from here'
      : look.edits
        ? `New version of “${shortened(look.edits.said, titleWords)}”`
        : tree?.followed.has(look.place) === false
          ? 'Go on in this branch'
          : 'New branch from here',
  }
}

/** The height that the panel takes from the message field, at the usual text size. */
export const panelHeight = ({ look, goesOn, whyNot, forgotten }: Standing, brief: boolean): number => {
  if (brief) return target
  if (!goesOn) return target + (whyNot === '' ? 0 : target)
  const { files } = look
  const saysFiles =
    files?._tag === 'Differ' ? files.files.length > 0 : files?._tag === 'Stay' && files.why !== notInGit
  return target * (1 + (saysFiles ? 1 : 0) + (forgotten > 0 ? 1 : 0))
}

/** What a send does from the place looked at. A `brief` one leaves its room to a call that waits for an answer. */
export const PlacePanel = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  { look, goesOn, whyNot, forgotten, title }: Standing,
  {
    works,
    writesNotes,
    brief,
  }: { readonly works: boolean; readonly writesNotes: boolean; readonly brief: boolean },
) =>
  h.view
    .key('place')
    .prop('testID', 'chat-place-panel')
    .style({
      backgroundColor: palette.page,
      borderTopLeftRadius: 19,
      borderTopRightRadius: 19,
      ...(goesOn ? { borderBottomWidth: 1, borderBottomColor: palette.line } : { borderRadius: 19 }),
    })
    .children(
      PanelLine(
        h,
        'title',
        h.text
          .key('text')
          .prop('numberOfLines', 1)
          .style({ flex: 1, fontSize: 15, lineHeight: 20, fontWeight: '500', color: palette.text })
          .children(title),
        WordButton(h, { color: palette.way }, 'Back to latest', AppMessage.PressedLatest()),
      ),
      brief || goesOn || whyNot === ''
        ? null
        : h.text
            .key('why')
            .prop('numberOfLines', 2)
            .style({
              paddingHorizontal: 14,
              paddingBottom: 12,
              fontSize: 15,
              lineHeight: 20,
              color: palette.muted,
            })
            .children(whyNot),
      brief || !goesOn ? null : FilesLine(h, palette, open, look),
      brief || !goesOn ? null : SummaryLine(h, palette, open, look, forgotten, { works, writesNotes }),
    )

const Told = (h: H, palette: ChatPalette, key: string, label: string, onPress: AppMessage) =>
  Pressable(h, { onPress, props: { pressedStyle } })
    .key(key)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({ minHeight: target, justifyContent: 'center' })
    .children(
      h.text
        .style({ fontSize: 14, lineHeight: 19, color: palette.muted, textDecorationLine: 'underline' })
        .children(label),
    )

/** What went along with a message that was sent from another place. */
export const Departure = (h: H, palette: ChatPalette, row: ChatUserRow, tree: ChatTree | undefined) => {
  const departure = departureOf(row, tree)
  if (departure === undefined) return null
  const { restored, note, entry } = row
  return h.view
    .key('departure')
    .prop('testID', 'chat-departure')
    .style({
      flexDirection: 'row',
      flexWrap: 'wrap',
      alignItems: 'center',
      justifyContent: 'flex-end',
      columnGap: 14,
      minHeight: 32,
    })
    .children(
      h.text.key('how').style({ fontSize: 14, lineHeight: 19, color: palette.way }).children(departure),
      restored === undefined
        ? null
        : Told(
            h,
            palette,
            'files',
            `${countedFiles(restored.changes)} went back`,
            AppMessage.PressedShowRestored({ entry }),
          ),
      note === undefined
        ? null
        : Told(
            h,
            palette,
            'summary',
            'The agent got a summary',
            AppMessage.PressedShowSentSummary({ text: note }),
          ),
    )
}

const MarkButton = (
  h: H,
  palette: ChatPalette,
  icon: ChatIcon,
  label: string,
  onPress: AppMessage | undefined,
) =>
  Pressable(h, { onPress, props: { disabled: onPress === undefined, pressedStyle } })
    .key(label)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled: onPress === undefined })
    .style({
      width: target,
      height: target,
      alignItems: 'center',
      justifyContent: 'center',
      opacity: onPress === undefined ? 0.3 : 1,
    })
    .children(Icon(h, icon, 16, palette.muted))

export const Versions = (
  h: H,
  palette: ChatPalette,
  tree: ChatTree,
  { entry, versions = [] }: ChatUserRow,
) => {
  const at = versions.indexOf(entry)
  if (at < 0 || versions.length < 2) return null
  const to = (version: number | undefined) =>
    version === undefined || !tree.places.has(version)
      ? undefined
      : AppMessage.PressedVersion({ entry: version })
  return h.view
    .key('versions')
    .prop('testID', 'chat-versions')
    .style({ flexDirection: 'row', alignItems: 'center' })
    .children(
      MarkButton(h, palette, 'previous', 'Previous version', to(versions[at - 1])),
      h.text
        .key('at')
        .prop('accessibilityLabel', `Version ${at + 1} of ${versions.length}`)
        .style({ fontSize: 14, color: palette.muted, fontVariant: ['tabular-nums'] })
        .children(`${at + 1}/${versions.length}`),
      MarkButton(h, palette, 'chevron', 'Next version', to(versions[at + 1])),
    )
}

export const EditButton = (h: H, palette: ChatPalette, tree: ChatTree, { id, entry }: ChatUserRow) =>
  takesVersions(tree, entry)
    ? MarkButton(h, palette, 'edit', 'Edit message', AppMessage.PressedEditMessage({ rowId: id }))
    : null

/** The chat as it stood at the place looked at, where nothing runs. */
export const viewAt = (view: ChatView, looks: boolean): ChatView => {
  const { looked, state } = view
  if (!looks || !looked || !state) return view
  const known = viewsAt.get(view)
  if (known) return known
  const at: ChatView = {
    ...view,
    rows: looked.rows,
    older: looked.older,
    state: { ...state, status: 'idle' },
    waiting: { ...view.waiting, calls: [] },
  }
  viewsAt.set(view, at)
  return at
}
const viewsAt = new WeakMap<ChatView, ChatView>()
