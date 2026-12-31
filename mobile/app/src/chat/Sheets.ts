import { KeyboardAvoidingView, Modal, Pressable, SafeArea, VirtualList } from '@effect/ui-native/kit'
import type { ChangedFile, ChangedFiles, Look } from 'attn-phone-core/chat/look'
import { foldersOf, nameOf, restoresFiles, type Folder } from 'attn-phone-core/chat/look'
import { counted, countedFiles, countedMessages, grouped } from 'attn-phone-core/chat/words'
import { Schema } from 'effect'
import { textBlocks } from '../longText'
import { AppMessage, ChangedFiles as Changed, FileDiff, type OpenSession } from '../model'
import { monospace } from '../monospace'
import type { ChatPalette, H } from '../ui'
import { Icon, Spinner, turning } from './Marks'
import { filesMove, filesTitle, type Standing } from './Place'
import { patchColor } from './CallCard'
import { Retry } from './Rows'
import { Lines, linesSaid } from './Tree'

const Failed = Schema.Struct({ failed: Schema.String })

const Restored = Schema.Struct({
  shows: Schema.Literal('restored'),
  entry: Schema.Finite,
  files: Schema.NullOr(Schema.Union([Changed, Failed])),
})

export const Sheet = Schema.Struct({
  shown: Schema.Union([
    Schema.Struct({ shows: Schema.Literal('files') }),
    Restored,
    Schema.Struct({ shows: Schema.Literal('summary') }),
    Schema.Struct({ shows: Schema.Literal('sent summary'), text: Schema.String }),
  ]),
  sought: Schema.String,
  folders: Schema.ReadonlySet(Schema.String),
  file: Schema.NullOr(Schema.String),
  diffs: Schema.Record(Schema.String, Schema.Union([FileDiff, Failed])),
})
export type Sheet = typeof Sheet.Type

export const sheetOf = (shown: Sheet['shown']): Sheet => ({
  shown,
  sought: '',
  folders: new Set(),
  file: null,
  diffs: {},
})

/** The sheet after a message about it, or undefined for any other message. */
export const sheetAfter = (sheet: Sheet, message: AppMessage): Sheet | undefined => {
  switch (message._tag) {
    case 'SucceededReadRestored':
    case 'FailedReadRestored': {
      const { shown } = sheet
      if (shown.shows !== 'restored' || shown.entry !== message.entry) return sheet
      const files = message._tag === 'SucceededReadRestored' ? message.files : { failed: message.message }
      return { ...sheet, shown: { ...shown, files } }
    }
    case 'ChangedFileSearch':
      return { ...sheet, sought: message.value }
    case 'PressedFolder': {
      const folders = new Set(sheet.folders)
      if (!folders.delete(message.path)) folders.add(message.path)
      return { ...sheet, folders }
    }
    case 'SucceededReadFileDiff':
      return { ...sheet, diffs: { ...sheet.diffs, [message.path]: message.diff } }
    case 'FailedReadFileDiff':
      return { ...sheet, diffs: { ...sheet.diffs, [message.path]: { failed: message.message } } }
    default:
      return undefined
  }
}

// The sizes of the sheet in play.html on s-t0xqm1, at 390 px.
const rowHeight = 44
const foldsAbove = 20
const pressedStyle = { opacity: 0.6 }

type SheetRow =
  | { readonly key: string; readonly kind: 'folder'; readonly folder: Folder; readonly open: boolean }
  | {
      readonly key: string
      readonly kind: 'file'
      readonly file: ChangedFile
      readonly nested: boolean
      readonly open: boolean
    }
  | { readonly key: string; readonly kind: 'patch'; readonly patch: string }
  | { readonly key: string; readonly kind: 'told'; readonly told: string }
  | { readonly key: string; readonly kind: 'reading' }
  | { readonly key: string; readonly kind: 'failed'; readonly path: string; readonly why: string }

const untold = { binary: 'This file is binary.', 'too long': 'This change is too long to show here.' }

const diffRows = (path: string, diff: Sheet['diffs'][string] | undefined): ReadonlyArray<SheetRow> => {
  const key = `diff/${path}`
  if (diff === undefined) return [{ key, kind: 'reading' }]
  if ('failed' in diff) return [{ key, kind: 'failed', path, why: diff.failed }]
  if ('none' in diff) return [{ key, kind: 'told', told: untold[diff.none] }]
  return textBlocks(diff.patch).map((patch, at) => ({ key: `${key}/${at}`, kind: 'patch' as const, patch }))
}

const rowsOf = (files: ReadonlyArray<ChangedFile>, sheet: Sheet): ReadonlyArray<SheetRow> => {
  const fileRows = (file: ChangedFile, nested: boolean): ReadonlyArray<SheetRow> => {
    const open = sheet.file === file.path
    return [
      { key: `file/${file.path}`, kind: 'file', file, nested, open },
      ...(open ? diffRows(file.path, sheet.diffs[file.path]) : []),
    ]
  }
  if (files.length <= foldsAbove) return files.flatMap((file) => fileRows(file, false))
  return foldersOf(files, sheet.sought).flatMap((folder) => {
    const open = sheet.sought.trim() !== '' || sheet.folders.has(folder.path)
    return [
      { key: `folder/${folder.path}`, kind: 'folder' as const, folder, open },
      ...(open ? folder.files.flatMap((file) => fileRows(file, true)) : []),
    ]
  })
}

const Row = (h: H, palette: ChatPalette, label: string, open: boolean, onPress: AppMessage) =>
  Pressable(h, { onPress, props: { pressedStyle } })
    .key('row')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { expanded: open })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      minHeight: rowHeight,
      paddingHorizontal: 18,
    })

const Patch = (h: H, palette: ChatPalette, patch: string) =>
  h.text
    .prop('selectable', true)
    .style({
      ...monospace,
      fontSize: 12.5,
      lineHeight: 19,
      color: palette.text,
      backgroundColor: palette.sunken,
      paddingHorizontal: 18,
      paddingVertical: 4,
    })
    .children(
      ...patch.split('\n').map((line, at) =>
        h.text
          .key(String(at))
          .style({ color: patchColor(palette, line) })
          .children(at === 0 ? line : `\n${line}`),
      ),
    )

const SheetItem = (h: H, palette: ChatPalette, row: SheetRow) => {
  const aside = h.view.style({
    flexDirection: 'row',
    alignItems: 'center',
    gap: 12,
    minHeight: rowHeight,
    paddingHorizontal: 18,
  })
  const said = (text: string) =>
    h.text
      .key('said')
      .style({ flexShrink: 1, fontSize: 15, lineHeight: 20, color: palette.muted })
      .children(text)
  switch (row.kind) {
    case 'folder': {
      const { path, files, added, removed } = row.folder
      const name = path === '' ? 'the folder itself' : path
      return Row(
        h,
        palette,
        [name, countedFiles(files.length), ...linesSaid(added, removed)].join(', '),
        row.open,
        AppMessage.PressedFolder({ path }),
      )
        .prop('testID', 'chat-folder')
        .children(
          turning
            .key('mark')
            .prop('angle', row.open ? 90 : 0)
            .children(Icon(h, 'chevron', 14, palette.muted)),
          h.text
            .key('name')
            .prop('numberOfLines', 1)
            .prop('ellipsizeMode', 'head')
            .style({ flexShrink: 1, fontSize: 15.5, color: palette.text })
            .children(name),
          h.text
            .key('count')
            .style({ flex: 1, fontSize: 14, color: palette.muted })
            .children(grouped(files.length)),
          Lines(h, palette, added, removed, 14),
        )
    }
    case 'file': {
      const { path, added, removed, how } = row.file
      const slash = path.length - nameOf(row.file).length
      const moves = how === 'changes' ? null : how
      return Row(
        h,
        palette,
        [path, ...(moves ? [moves] : []), ...linesSaid(added, removed)].join(', '),
        row.open,
        AppMessage.PressedChangedFile({ path }),
      )
        .prop('testID', 'chat-changed-file')
        .style({ paddingLeft: row.nested ? 42 : 18 })
        .children(
          h.text
            .key('name')
            .prop('numberOfLines', 1)
            .prop('ellipsizeMode', 'head')
            .style({ flex: 1, fontSize: 15.5, color: palette.text })
            .children(
              row.nested || slash === 0
                ? null
                : h.text.key('folder').style({ color: palette.muted }).children(path.slice(0, slash)),
              path.slice(slash),
            ),
          moves === null
            ? null
            : h.text.key('how').style({ flexShrink: 0, fontSize: 14, color: palette.muted }).children(moves),
          Lines(h, palette, added, removed, 14),
        )
    }
    case 'patch':
      return Patch(h, palette, row.patch)
    case 'told':
      return aside.children(said(row.told))
    case 'reading':
      return aside.children(Spinner(h, palette, 14))
    case 'failed':
      return aside.children(
        said(`Couldn’t read this change: ${row.why}`),
        Retry(h, palette, AppMessage.PressedChangedFile({ path: row.path })).key('again'),
      )
  }
}

const Search = (h: H, palette: ChatPalette, sought: string) =>
  h.input
    .key('search')
    .value(sought)
    .placeholder('Find a file')
    .prop('accessibilityLabel', 'Find a file')
    .prop('placeholderTextColor', palette.muted)
    .prop('autoCapitalize', 'none')
    .prop('autoCorrect', false)
    .style({
      height: rowHeight,
      marginHorizontal: 10,
      marginTop: 10,
      marginBottom: 4,
      paddingHorizontal: 12,
      paddingVertical: 0,
      borderRadius: 10,
      borderWidth: 1,
      borderColor: palette.line,
      fontSize: 16,
      color: palette.text,
    })
    .on('input', ({ value }) => AppMessage.ChangedFileSearch({ value }))

const FileRows = (h: H, palette: ChatPalette, files: ReadonlyArray<ChangedFile>, sheet: Sheet) => {
  const rows = rowsOf(files, sheet)
  if (rows.length === 0)
    return h.text
      .key('none')
      .style({ flex: 1, padding: 18, fontSize: 15, color: palette.muted })
      .children('No file has that name.')
  return h.view
    .key('files')
    .style({ flex: 1 })
    .children(
      VirtualList(h, {
        key: 'changed-files',
        props: { keys: rows.map(({ key }) => key), itemSize: rowHeight },
        view: (list) =>
          list
            .list(
              h.scroll
                .prop('testID', 'chat-changed-files')
                .prop('keyboardShouldPersistTaps', 'handled')
                .style({ flex: 1 }),
            )
            .children(
              ...list.items.map((index) => {
                const row = rows[index]!
                return list.item({
                  index,
                  element: h.view.key(row.key).children(SheetItem(h, palette, row) as any),
                })
              }),
            ),
      }),
    )
}

type Foot = { readonly label: string; readonly onPress: AppMessage }

const done: Foot = { label: 'Done', onPress: AppMessage.PressedCloseSheet() }

const FootButton = (h: H, palette: ChatPalette, { label, onPress }: Foot, main: boolean) =>
  Pressable(h, { onPress, props: { pressedStyle: { opacity: 0.7 } } })
    .key(label)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({
      flex: 1,
      minHeight: 44,
      alignItems: 'center',
      justifyContent: 'center',
      borderRadius: 12,
      backgroundColor: main ? palette.way : palette.sunken,
    })
    .children(
      h.text
        .style({ fontSize: 16, fontWeight: '600', color: main ? palette.onWay : palette.text })
        .children(label),
    )

type Heading = { readonly title: string; readonly sub: string; readonly lines?: ChangedFiles }

const Head = (h: H, palette: ChatPalette, { title, sub, lines }: Heading) => {
  const counts = lines ? Lines(h, palette, lines.added, lines.removed, 14.5) : null
  return h.view
    .key('head')
    .style({
      flexDirection: 'row',
      paddingLeft: 18,
      paddingRight: 6,
      paddingBottom: 12,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      h.view
        .key('said')
        .style({ flex: 1, paddingTop: 14, gap: 3 })
        .children(
          h.text
            .key('title')
            .prop('accessibilityRole', 'header')
            .style({ fontSize: 17, lineHeight: 23, fontWeight: '600', color: palette.text })
            .children(title),
          sub === '' && counts === null
            ? null
            : h.text
                .key('sub')
                .style({ fontSize: 14.5, lineHeight: 20, color: palette.muted })
                .children(counts, counts && sub !== '' ? ' · ' : null, sub),
        ),
      Pressable(h, { onPress: AppMessage.PressedCloseSheet(), props: { pressedStyle } })
        .key('close')
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', 'Close')
        .style({ width: 44, height: 44, marginTop: 4, alignItems: 'center', justifyContent: 'center' })
        .children(Icon(h, 'close', 20, palette.text)),
    )
}

const Frame = (
  h: H,
  palette: ChatPalette,
  head: Heading,
  feet: ReadonlyArray<Foot>,
  ...body: ReadonlyArray<any>
) =>
  Modal(h, {
    onRequestClose: AppMessage.PressedCloseSheet(),
    animationType: 'fade',
    transparent: true,
  }).children(
    KeyboardAvoidingView(h, {
      key: 'sheet',
      view: (avoiding) =>
        avoiding.root(h.view.style({ flex: 1 })).children(
          h.view
            .key('above-keyboard')
            .style({ flex: 1 })
            .children(
              Pressable(h, { onPress: AppMessage.PressedCloseSheet() })
                .key('shade')
                .prop('accessibilityElementsHidden', true)
                .prop('importantForAccessibility', 'no')
                .style({
                  position: 'absolute',
                  left: 0,
                  right: 0,
                  top: 0,
                  bottom: 0,
                  backgroundColor: palette.shade,
                }),
              h.view.key('under').prop('pointerEvents', 'none').style({
                position: 'absolute',
                left: 0,
                right: 0,
                bottom: 0,
                height: 80,
                backgroundColor: palette.surface,
              }),
              SafeArea(h)
                .key('safe')
                .prop('pointerEvents', 'box-none')
                .style({ flex: 1 })
                .children(
                  h.view
                    .key('sheet')
                    .prop('testID', 'chat-sheet')
                    .prop('accessibilityViewIsModal', true)
                    .style({
                      flex: 1,
                      marginTop: 10,
                      backgroundColor: palette.surface,
                      borderTopLeftRadius: 18,
                      borderTopRightRadius: 18,
                      overflow: 'hidden',
                    })
                    .children(
                      Head(h, palette, head),
                      ...body,
                      feet.length === 0
                        ? null
                        : h.view
                            .key('foot')
                            .style({
                              flexDirection: 'row',
                              gap: 10,
                              paddingHorizontal: 18,
                              paddingVertical: 10,
                              borderTopWidth: 1,
                              borderTopColor: palette.line,
                            })
                            .children(
                              ...feet.map((foot, at) => FootButton(h, palette, foot, at === feet.length - 1)),
                            ),
                    ),
                ),
            ),
        ),
    }),
  )

const besides = ({ commits, leftOut }: ChangedFiles): ReadonlyArray<string> => [
  ...(commits > 0
    ? [`Your ${counted(commits, 'commit', 'commits')} since then stay${commits === 1 ? 's' : ''} in git.`]
    : []),
  ...(leftOut > 0 ? [`${grouped(leftOut)} more stay${leftOut === 1 ? 's' : ''}: attn kept no copy.`] : []),
]

const FilesSheet = (
  h: H,
  palette: ChatPalette,
  sheet: Sheet,
  files: ChangedFiles,
  told: { readonly subject: string; readonly verb: string },
  sub: string,
  feet: ReadonlyArray<Foot>,
) =>
  Frame(
    h,
    palette,
    { title: `${told.subject} ${told.verb}`, sub, lines: files },
    feet,
    files.files.length > foldsAbove ? Search(h, palette, sheet.sought) : null,
    FileRows(h, palette, files.files, sheet),
  )

const PlaceFilesSheet = (h: H, palette: ChatPalette, open: OpenSession, look: Look, sheet: Sheet) => {
  const { files } = look
  if (files?._tag !== 'Differ') return null
  const restores = restoresFiles(look)
  return FilesSheet(
    h,
    palette,
    sheet,
    files,
    filesTitle(files, restores),
    restores
      ? ['The branch you leave keeps its files. You can restore them there.', ...besides(files)].join(' ')
      : ['This is what restoring would change.', ...besides(files)].join(' '),
    [
      {
        label: restores ? 'Keep current files' : `Restore ${countedFiles(files.files.length)}`,
        onPress: AppMessage.PressedRestore(open),
      },
      done,
    ],
  )
}

const RestoredSheet = (
  h: H,
  palette: ChatPalette,
  sheet: Sheet,
  { files, entry }: Extract<Sheet['shown'], { readonly shows: 'restored' }>,
) => {
  if (files !== null && !('failed' in files))
    return FilesSheet(
      h,
      palette,
      sheet,
      files,
      filesMove(files, 'went back', 'went back'),
      'The branch that you left keeps its files.',
      [],
    )
  return Frame(
    h,
    palette,
    { title: 'Files that went back', sub: '' },
    [],
    h.view
      .key('files')
      .style({ flex: 1, alignItems: 'center', justifyContent: 'center', gap: 12, padding: 24 })
      .children(
        files === null
          ? Spinner(h, palette, 20)
          : h.text
              .key('why')
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 15, color: palette.muted, textAlign: 'center' })
              .children(`Couldn’t read the files: ${files.failed}`),
        files === null ? null : Retry(h, palette, AppMessage.PressedShowRestored({ entry })).key('again'),
      ),
  )
}

const summaryText = (palette: ChatPalette) => ({ fontSize: 16, lineHeight: 23, color: palette.text }) as const

const SummarySheet = (h: H, palette: ChatPalette, open: OpenSession, { look, forgotten }: Standing) =>
  look.summary?._tag !== 'Written'
    ? null
    : Frame(
        h,
        palette,
        {
          title: `Summary of ${countedMessages(forgotten)}`,
          sub: 'The agent reads it with your message. You can edit it.',
        },
        [{ label: 'Remove', onPress: AppMessage.PressedRemoveSummary(open) }, done],
        h.input
          .key('summary')
          .value(look.summary.text)
          .prop('multiline', true)
          .prop('accessibilityLabel', 'Summary')
          .style({
            flex: 1,
            marginHorizontal: 10,
            marginVertical: 10,
            padding: 12,
            borderRadius: 10,
            backgroundColor: palette.sunken,
            textAlignVertical: 'top',
            ...summaryText(palette),
          })
          .on('input', ({ value }) => AppMessage.ChangedSummary({ ...open, value })),
      )

const SentSummarySheet = (h: H, palette: ChatPalette, text: string) =>
  Frame(
    h,
    palette,
    { title: 'The agent got this summary', sub: 'Of the branch that you left.' },
    [],
    h.scroll
      .key('summary')
      .style({ flex: 1 })
      .prop('contentContainerStyle', { padding: 18 })
      .children(h.text.prop('selectable', true).style(summaryText(palette)).children(text)),
  )

export const SheetOver = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  sheet: Sheet,
  standing: Standing | undefined,
) => {
  const { shown } = sheet
  switch (shown.shows) {
    case 'files':
      return standing ? PlaceFilesSheet(h, palette, open, standing.look, sheet) : null
    case 'restored':
      return RestoredSheet(h, palette, sheet, shown)
    case 'summary':
      return standing ? SummarySheet(h, palette, open, standing) : null
    case 'sent summary':
      return SentSummarySheet(h, palette, shown.text)
  }
}
