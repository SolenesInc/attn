import * as Native from '@effect/ui-native/Native'
import { Image, Pressable } from '@effect/ui-native/kit'
import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import { isFileLink } from 'attn-phone-core/files'
import { clockTime, dayName, sameDay } from 'attn-phone-core/chat/words'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeFilesApi, homeNotebookApi, homeSessionFilesApi } from 'attn-phone-core/link'
import { splitFrontmatter } from 'attn-phone-core/plans'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema, Stream } from 'effect'
import { AttnDocBody, parsedAttnDocText } from './AttnDoc'
import { CommentBar, CommentSheet } from './CommentBar'
import { ReadComments, commentedFile, emptyComment, fileKey, shownByOf, takesComments } from './fileComments'
import { textBlocks } from './longText'
import { AppMessage, FileComments, FileNamed, isOwnerMessage, type OwnerModel, type Passage } from './model'
import { Markdown, plainContext, pressLink, type MarkdownContext } from './Markdown'
import { idsInText, mentionedIn, mentionsShown, wordsShown } from './mentions'
import { monospace } from './monospace'
import { Owner } from './Owner'
import { Page, ZoomView, diagramShown, pageScroll, paletteOf, zoomWidths } from './Page'
import { Phone, type FileNews } from './Phone'
import { ReviewButton } from './planReviews'
import { keepsPlace } from './readingPlace'
import { mounted, navigationOf } from './routes'
import { OpenedFile, SavedFile } from './savedFiles'
import { Alert, PrimaryButton, QuietButton, type H, type Palette } from './ui'

// 256 KiB of code takes React Native about 1.5 s to lay out on an Android emulator, and 64 KiB under 0.5 s.
export const shownTextBytes = 256 << 10

const FileState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('opening') }),
  Schema.Struct({ status: Schema.Literal('receiving'), file: OpenedFile, received: Schema.Finite }),
  Schema.Struct({ status: Schema.Literal('saved'), file: SavedFile, text: Schema.NullOr(Schema.String) }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String, refused: Schema.Boolean }),
])
type FileState = typeof FileState.Type

const ShownArgs = { path: Schema.String, mediaType: Schema.String }

export class ReadFile extends Command.Service<ReadFile>()('attn/ReadFile', {
  args: { path: Schema.String, atMost: Schema.Finite },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ path, atMost }) =>
        phone.readFile(path, atMost).pipe(
          Effect.match({
            onSuccess: (text) => AppMessage.ReadFileText({ text }),
            onFailure: ({ message }) => AppMessage.NotedOnFile({ note: message }),
          }),
        )
    }),
  )
}

const unshown = (os: string, { name, kind, mediaType }: SavedFile) => {
  if (kind !== HomeGatewayFileKind.Video)
    return `No app on this phone opens ${name}. Share it to one that does.`
  if (os === 'ios' && mediaType === 'video/webm')
    return 'iPhone plays no WebM video. Share this one to an app that does, or play it on your computer.'
  return `This phone cannot play ${name}. Share it to an app that can, or play it on your computer.`
}

export class ShowFile extends Command.Service<ShowFile>()('attn/ShowFile', {
  args: { how: Schema.Literals(['play', 'open']), ...ShownArgs, unshown: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ how, unshown, ...file }) =>
        phone.showFile(how, file).pipe(
          Effect.match({
            onSuccess: (shown) => AppMessage.NotedOnFile({ note: shown ? '' : unshown }),
            onFailure: ({ message }) => AppMessage.NotedOnFile({ note: message }),
          }),
        )
    }),
  )
}

export class ShareFile extends Command.Service<ShareFile>()('attn/ShareFile', {
  args: ShownArgs,
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return (file) =>
        phone.shareFile(file).pipe(
          Effect.match({
            onSuccess: () => AppMessage.NotedOnFile({ note: '' }),
            onFailure: ({ message }) => AppMessage.NotedOnFile({ note: message }),
          }),
        )
    }),
  )
}

const howShown = ({ kind }: SavedFile) => (kind === HomeGatewayFileKind.Video ? 'play' : 'open')

const show = (os: string, file: SavedFile) =>
  ShowFile.make({
    how: howShown(file),
    path: file.path,
    mediaType: file.mediaType,
    unshown: unshown(os, file),
  })

const readsText = ({ kind }: SavedFile) =>
  kind === HomeGatewayFileKind.Markdown || kind === HomeGatewayFileKind.Text

const onceSaved = (os: string, file: SavedFile) => {
  if (readsText(file))
    return [ReadFile.make({ path: file.path, atMost: isAttnDoc(file) ? file.bytes : shownTextBytes })]
  return file.kind === HomeGatewayFileKind.Video || file.kind === HomeGatewayFileKind.PDF
    ? [show(os, file)]
    : []
}

const heard = (news: FileNews): AppMessage => {
  switch (news._tag) {
    case 'Receiving':
      return AppMessage.ReceivedFilePart({ file: news.file, received: news.received })
    case 'Saved':
      return AppMessage.SavedFile({ file: news.file })
    case 'Failed':
      return AppMessage.FailedFile({ message: news.message, refused: news.refused })
  }
}

const fileNews = (named: FileNamed, attempt: number) => {
  const { pairingId, target } = named
  return Subscription.make('file', [JSON.stringify(named), attempt], () =>
    Stream.unwrap(
      Effect.map(Phone, (phone) =>
        phone.openFile(pairingId, {
          target,
          shownBy: shownByOf(named),
        }),
      ),
    ).pipe(Stream.map(heard)),
  )
}

const homeOf = (owner: OwnerModel, pairingId: string) =>
  owner.homes.find((home) => home.pairing.id === pairingId)

const apiFor = ({ notebook }: FileNamed) => (notebook === undefined ? homeFilesApi : homeNotebookApi)

const servedBy = (owner: OwnerModel, named: FileNamed) => {
  const home = homeOf(owner, named.pairingId)
  return home?.status === 'online' && home.api >= apiFor(named)
}

export const sizeText = (bytes: number): string => {
  if (bytes < 1000) return `${bytes} B`
  if (bytes < 999_500) return `${Math.round(bytes / 1000)} KB`
  return `${(bytes / 1_000_000).toFixed(1)} MB`
}

const isAttnDoc = ({ name }: OpenedFile) => /\.attndoc$/i.test(name)

const visualsOf = (state: FileState, pairingId: string) => {
  const text = state.status === 'saved' ? state.text : null
  const none = { markdowns: [], diagrams: [], mentioned: [], ages: true }
  if (state.status !== 'saved' || text === null) return none
  if (isAttnDoc(state.file)) {
    const { diagrams, ids } = parsedAttnDocText(text)
    return { ...none, diagrams: [...diagrams], mentioned: mentionedIn(pairingId, ids) }
  }
  return state.file.kind === HomeGatewayFileKind.Markdown
    ? {
        ...none,
        markdowns: [splitFrontmatter(text).body],
        mentioned: mentionedIn(pairingId, idsInText(text)),
      }
    : none
}

const Said = (h: H, palette: Palette, text: string) =>
  h.text.style({ fontSize: 14, lineHeight: 20, color: palette.muted }).children(text)

const Progress = (h: H, palette: Palette, file: OpenedFile, received: number) =>
  h.view.style({ gap: 10 }).children(
    h.view
      .prop('testID', 'file-progress')
      .prop('accessible', true)
      .prop('accessibilityRole', 'progressbar')
      .prop('accessibilityLabel', `Receiving ${file.name}`)
      .prop('accessibilityValue', { min: 0, max: file.bytes, now: received })
      .style({ height: 6, borderRadius: 3, backgroundColor: palette.sunken, overflow: 'hidden' })
      .children(
        h.view.style({
          height: 6,
          width: `${file.bytes === 0 ? 100 : (100 * received) / file.bytes}%`,
          backgroundColor: palette.accent,
        }),
      ),
    Said(h, palette, `${sizeText(received)} of ${sizeText(file.bytes)}`),
  )

const showLabel = (file: SavedFile) => {
  switch (file.kind) {
    case HomeGatewayFileKind.Video:
      return 'Play'
    case HomeGatewayFileKind.PDF:
    case HomeGatewayFileKind.Picture:
      return 'Open'
    default:
      return null
  }
}

type Blocks = Readonly<Record<string, boolean>>

const Doc = (h: H, owner: OwnerModel, pairingId: string, file: SavedFile, text: string, toggled: Blocks) => {
  const home = homeOf(owner, pairingId)
  return h.view.prop('testID', 'file-attndoc').children(
    AttnDocBody(
      h,
      {
        palette: paletteOf(owner),
        dark: owner.dark,
        pairingId,
        profileId: home?.pairing.profileId ?? '',
        live: false,
        canToggleTodo: false,
        seeds: home?.garden ?? [],
        diagram: diagramShown(owner),
        mention: mentionsShown(owner, pairingId),
        mentions: wordsShown(owner, pairingId),
        press: pressIn(pairingId, file),
        ...(file.notebookPath === undefined
          ? {}
          : { openNote: (target: string) => AppMessage.PressedFile({ pairingId, target, notebook: '' }) }),
        toggleOpen: (blockId, defaultCollapsed) => toggled[blockId] ?? !defaultCollapsed,
        optimisticTodo: () => null,
        togglingTodo: false,
      },
      parsedAttnDocText(text).parsed,
    ),
  )
}

const pressIn = (pairingId: string, { notebookPath }: SavedFile) =>
  notebookPath === undefined
    ? (url: string) => AppMessage.PressedLink({ url })
    : pressLink({ pairingId, notebook: notebookPath })

const isCut = (file: SavedFile) => file.bytes > shownTextBytes && !isAttnDoc(file)

const passageOf = (file: SavedFile, text: string, from: number, to: number): Passage => {
  const passage = splitFrontmatter(text).body.slice(from, to)
  return {
    from,
    to,
    text: passage,
    isUnique: !isCut(file) && text.indexOf(passage) === text.lastIndexOf(passage),
  }
}

type Drawing = Pick<OwnerModel, 'homes' | 'lookedUp' | 'words' | 'logos' | 'dark' | 'os' | 'diagrams'>

const passagesOf = (
  h: H,
  palette: Palette,
  chosen: Passage | null,
  body: string,
): Pick<MarkdownContext, 'passage'> => ({
  passage: (key, node, shown) => {
    const from = node.position?.start.offset
    const to = node.position?.end.offset
    if (from === undefined || to === undefined || (node.type === 'code' && node.lang === 'mermaid'))
      return shown
    const isChosen =
      chosen !== null && chosen.from === from && chosen.to === to && chosen.text === body.slice(from, to)
    return [
      Pressable(h, { onPress: AppMessage.PressedPassage({ from, to }) })
        .key(key)
        .prop('testID', isChosen ? 'passage-chosen' : 'passage')
        .prop('accessible', false)
        .style({
          gap: 10,
          marginHorizontal: -6,
          paddingHorizontal: 6,
          marginVertical: -3,
          paddingVertical: 3,
          borderRadius: 6,
          backgroundColor: isChosen ? `${palette.accent}30` : 'transparent',
        })
        .children(...shown),
    ]
  },
})

const drawMarkdown = (
  h: H,
  pairingId: string,
  file: SavedFile,
  text: string,
  chosen: Passage | null,
  takesPassages: boolean,
  homes: Drawing['homes'],
  lookedUp: Drawing['lookedUp'],
  words: Drawing['words'],
  logos: Drawing['logos'],
  diagrams: Drawing['diagrams'],
  dark: boolean,
  os: string,
) =>
  MarkdownFile(
    h,
    { homes, lookedUp, words, logos, diagrams, dark, os },
    pairingId,
    file,
    text,
    chosen,
    takesPassages,
  )

const LazyMarkdown = (h: H, owner: OwnerModel, named: FileNamed, file: SavedFile, text: string): any => {
  const { pairingId } = named
  const commented = commentedFile(named, file)
  const chosen = commented === null ? null : (owner.commentDrafts[fileKey(commented)]?.passage ?? null)
  const { homes, lookedUp, words, logos, diagrams, dark, os } = owner
  return h.lazy(
    drawMarkdown,
    pairingId,
    file,
    text,
    chosen,
    commented !== null,
    homes,
    lookedUp,
    words,
    logos,
    diagrams,
    dark,
    os,
  )
}

const MarkdownFile = (
  h: H,
  owner: Drawing,
  pairingId: string,
  file: SavedFile,
  text: string,
  chosen: Passage | null,
  takesPassages: boolean,
) => {
  const palette = paletteOf(owner)
  const { above, body } = splitFrontmatter(text)
  return h.view
    .prop('testID', 'file-markdown')
    .style({ gap: 14 })
    .children(
      above.trim() === ''
        ? null
        : h.text
            .prop('testID', 'file-frontmatter')
            .prop('selectable', true)
            .style({
              ...monospace,
              fontSize: 12,
              lineHeight: 17,
              color: palette.muted,
              borderLeftWidth: 2,
              borderLeftColor: palette.line,
              paddingLeft: 10,
            })
            .children(above),
      Markdown(
        h,
        {
          ...plainContext(
            palette,
            diagramShown(owner),
            mentionsShown(owner, pairingId),
            wordsShown(owner, pairingId),
            pressIn(pairingId, file),
          ),
          ...(takesPassages ? passagesOf(h, palette, chosen, body) : {}),
        },
        body,
      ),
    )
}

const Shown = (
  h: H,
  owner: OwnerModel,
  named: FileNamed,
  file: SavedFile,
  text: string | null,
  toggled: Blocks,
) => {
  const palette = paletteOf(owner)
  if (isAttnDoc(file)) return text === null ? null : Doc(h, owner, named.pairingId, file, text, toggled)
  switch (file.kind) {
    case HomeGatewayFileKind.Picture:
      return Image(h, { source: { uri: file.uri }, resizeMethod: 'resize' })
        .prop('testID', 'file-picture')
        .prop('accessibilityRole', 'image')
        .prop('accessibilityLabel', file.name)
        .style({ width: '100%', height: 420, resizeMode: 'contain' })
    case HomeGatewayFileKind.Markdown:
      return text === null ? null : LazyMarkdown(h, owner, named, file, text)
    case HomeGatewayFileKind.Text:
      return text === null
        ? null
        : h.view.prop('testID', 'file-text').children(
            ...textBlocks(text).map((block, index) =>
              h.text
                .key(String(index))
                .prop('selectable', true)
                .style({ ...monospace, fontSize: 13, lineHeight: 19, color: palette.text })
                .children(block),
            ),
          )
    case HomeGatewayFileKind.Video:
    case HomeGatewayFileKind.PDF:
      return null
    default:
      return Said(h, palette, 'attn shows no file of this kind. Share it to an app that does.')
  }
}

const Saved = (
  h: H,
  owner: OwnerModel,
  named: FileNamed,
  file: SavedFile,
  text: string | null,
  note: string,
  toggled: Blocks,
) => {
  const palette = paletteOf(owner)
  const label = showLabel(file)
  const made = file.copyMadeAt
  const cut = text !== null && isCut(file)
  return h.view
    .prop('testID', 'file-saved')
    .style({ gap: 14 })
    .children(
      made === null
        ? null
        : Said(
            h,
            palette,
            `${file.name} opened from the copy made ${sameDay(made, owner.now) ? '' : `${dayName(made, owner.now)}, `}${clockTime(made)}`,
          ),
      label === null ? null : PrimaryButton(h, palette, label, AppMessage.PressedShowFile(), false),
      note === '' ? null : Alert(h, palette, note),
      cut
        ? Said(
            h,
            palette,
            `The first ${sizeText(shownTextBytes)} of ${sizeText(file.bytes)}. Share the file to read all of it.`,
          )
        : null,
      readsText(file) && text === null && note === '' ? Said(h, palette, 'Opening…') : null,
      Shown(h, owner, named, file, text, toggled),
      QuietButton(h, palette, 'Share…', AppMessage.PressedShareFile()),
      Said(
        h,
        palette,
        `This phone keeps the file until ${dayName(file.keptUntil, owner.now)}. attn then deletes it the next time you open the app.`,
      ),
    )
}

const Waiting = (h: H, owner: OwnerModel, named: FileNamed, state: FileState) => {
  const palette = paletteOf(owner)
  const home = homeOf(owner, named.pairingId)
  if (home === undefined)
    return Alert(h, palette, 'This phone is no longer paired with the home of this file.')
  const { homeName } = home.pairing
  if (home.api > 0 && home.api < apiFor(named))
    return Alert(
      h,
      palette,
      `attn on ${homeName} is too old to open files on a phone. Update it to the latest attn.`,
    )
  const online = home.status === 'online'
  if (state.status === 'failed' && (state.refused || online))
    return h.view
      .style({ gap: 12 })
      .children(
        Alert(h, palette, state.message),
        QuietButton(h, palette, 'Try again', AppMessage.PressedRetryFile()),
      )
  return h.view
    .style({ gap: 12 })
    .children(
      state.status === 'receiving' ? Progress(h, palette, state.file, state.received) : null,
      online
        ? state.status === 'opening'
          ? Said(h, palette, 'Opening…')
          : null
        : Said(
            h,
            palette,
            state.status === 'opening'
              ? `The file opens when ${homeName} is connected.`
              : `The connection to ${homeName} dropped. The file goes on from here when it is back.`,
          ),
    )
}

const notePath = (state: FileState) =>
  state.status === 'saved' || state.status === 'receiving' ? state.file.notebookPath : undefined

const lastPart = (target: string) => {
  const path = target.replace(/[?#].*$/, '').replace(/(:[0-9]{1,7}){1,2}$/, '')
  const name = path.slice(path.lastIndexOf('/') + 1)
  try {
    return decodeURIComponent(name) || target
  } catch {
    return name || target
  }
}

const commentedIn = (state: FileState, named: FileNamed) =>
  state.status === 'saved' ? commentedFile(named, state.file) : null

/** The file that kept comments are on, when it did not open. */
const unopened = (named: FileNamed) =>
  named.entryId === undefined
    ? commentedFile(
        named,
        named.notebook === ''
          ? { notebookPath: named.target }
          : named.notebook === undefined
            ? { sessionPath: named.target }
            : {},
      )
    : null

/** Says whether the session showed the file from a home that is too old to take comments on it. */
const lacksComments = (home: Home | undefined, { sessionId }: FileNamed, file: SavedFile) =>
  sessionId !== undefined &&
  file.notebookPath === undefined &&
  home !== undefined &&
  home.api > 0 &&
  home.api < homeSessionFilesApi

/** What the comments on a file were read for: the home that answers now, and how many comments it has taken. */
const readingOf = (owner: OwnerModel, commented: FileNamed | null) =>
  commented !== null && takesComments(homeOf(owner, commented.pairingId), commented)
    ? `${owner.commentAnswers[fileKey(commented)]?.count ?? 0}`
    : null

export const FileScreen = Native.component({
  name: 'File',
  props: FileNamed,
  model: Schema.Struct({
    state: FileState,
    served: Schema.Boolean,
    attempt: Schema.Finite,
    note: Schema.String,
    toggled: Schema.Record(Schema.String, Schema.Boolean),
    zoom: Schema.NullOr(Schema.Struct({ kind: Schema.Literal('diagram'), svg: Schema.String })),
    zoomWidth: Schema.NullOr(Schema.Finite),
    comments: Schema.NullOr(FileComments),
    commentsRead: Schema.NullOr(Schema.String),
    showsComments: Schema.Boolean,
  }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: ({ state }, { pairingId }) => visualsOf(state, pairingId),
    },
  },
}).make({
  init: ($) =>
    $.set({
      state: { status: 'opening' },
      served: false,
      attempt: 0,
      note: '',
      toggled: {},
      zoom: null,
      zoomWidth: null,
      comments: null,
      commentsRead: null,
      showsComments: false,
    }).run(mounted),
  update: ($, message) => {
    const { state } = $.model
    const { os } = $.reads.owner
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const served = servedBy($.reads.owner, $.props)
        const commented = commentedIn(state, $.props)
        const commentsRead = readingOf($.reads.owner, commented)
        if (commented !== null && commentsRead !== $.model.commentsRead)
          return $.evolve({ served, commentsRead }).run(
            ...(commentsRead === null ? [] : [ReadComments.make({ file: commented })]),
          )
        if (served === $.model.served) return $.model
        return served && state.status === 'failed' && !state.refused
          ? $.evolve({ served, state: { status: 'opening' }, attempt: (attempt) => attempt + 1 })
          : $.evolve({ served })
      }
      case 'ReceivedFilePart':
        return $.evolve({ state: { status: 'receiving', file: message.file, received: message.received } })
      case 'SavedFile': {
        const saved = { status: 'saved' as const, file: message.file, text: null }
        const commented = commentedIn(saved, $.props)
        const commentsRead = readingOf($.reads.owner, commented)
        return $.evolve({ state: saved, commentsRead }).run(
          ...onceSaved(os, message.file),
          ...(commented !== null && commentsRead !== null ? [ReadComments.make({ file: commented })] : []),
        )
      }
      case 'ReadComments': {
        const { comments } = message
        const before = $.model.comments
        return $.evolve({
          comments:
            comments.error !== '' && before !== null ? { ...before, error: comments.error } : comments,
        })
      }
      case 'PressedPassage': {
        const commented = commentedIn(state, $.props)
        if (commented === null || state.status !== 'saved' || state.text === null) return $.model
        const passage = passageOf(state.file, state.text, message.from, message.to)
        const chosen = ($.reads.owner.commentDrafts[fileKey(commented)] ?? emptyComment).passage
        const isChosen = chosen?.from === passage.from && chosen.text === passage.text
        return $.send(Owner, AppMessage.ChosePassage({ file: commented, passage: isChosen ? null : passage }))
      }
      case 'PressedComments': {
        const commented = commentedIn(state, $.props)
        return $.evolve({ showsComments: true }).run(
          ...(commented !== null && $.model.commentsRead !== null
            ? [ReadComments.make({ file: commented })]
            : []),
        )
      }
      case 'PressedCloseComments':
        return $.evolve({ showsComments: false })
      case 'FailedFile':
        return $.evolve({ state: { status: 'failed', message: message.message, refused: message.refused } })
      case 'PressedRetryFile':
        return $.evolve({ state: { status: 'opening' }, attempt: (attempt) => attempt + 1 })
      case 'ReadFileText':
        return state.status === 'saved' ? $.evolve({ state: { ...state, text: message.text } }) : $.model
      case 'NotedOnFile':
        return $.evolve({ note: message.note })
      case 'PressedShowFile':
        return state.status === 'saved' ? $.evolve({ note: '' }).run(show(os, state.file)) : $.model
      case 'PressedShareFile':
        return state.status === 'saved'
          ? $.evolve({ note: '' }).run(
              ShareFile.make({ path: state.file.path, mediaType: state.file.mediaType }),
            )
          : $.model
      case 'PressedToggleAttnDocBlock': {
        const wasOpen = $.model.toggled[message.blockId] ?? !message.defaultCollapsed
        return $.evolve({ toggled: (toggled) => ({ ...toggled, [message.blockId]: !wasOpen }) })
      }
      case 'PressedLink':
        if (message.url.startsWith('#'))
          return $.evolve({ note: 'This link leads to another part of this note. Scroll to it here.' })
        return isFileLink(message.url)
          ? $.evolve({
              note: 'A phone opens the files that an ask, a chat or a seed links. Follow this link on your computer.',
            })
          : $.send(Owner, message)
      case 'PressedDiagram':
        return $.evolve({ zoom: { kind: 'diagram', svg: message.svg } })
      case 'PressedCloseZoom':
        return $.evolve({ zoom: null })
      case 'MeasuredZoom':
        return $.evolve({ zoomWidth: message.width })
      default: {
        const go = navigationOf(message)
        return go
          ? $.evolve({ showsComments: false }).run(go)
          : isOwnerMessage(message)
            ? $.send(Owner, message)
            : $.model
      }
    }
  },
  subscriptions: ({ model, props }) => [
    model.served &&
      (model.state.status === 'opening' || model.state.status === 'receiving') &&
      fileNews(props, model.attempt),
    model.zoom !== null && zoomWidths,
  ],
  view: (h, { state, note, toggled, zoom, zoomWidth, comments, showsComments }) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const commented = commentedIn(state, h.props)
    const old =
      state.status === 'saved' && lacksComments(homeOf(owner, h.props.pairingId), h.props, state.file)
    const barFile = commented ?? (old ? h.props : state.status === 'saved' ? null : unopened(h.props))
    const bar = barFile === null ? null : CommentBar(h, owner, barFile, comments, commented !== null || old)
    const name =
      state.status === 'saved' || state.status === 'receiving' ? state.file.name : lastPart(h.props.target)
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: '‹ Back' },
        keepsPlace(pageScroll(h, bar === null), `file/${h.props.pairingId}/${h.props.target}`).children(
          h.view
            .prop('testID', 'file-screen')
            .style({ gap: 14 })
            .children(
              h.props.notebook === undefined
                ? h.text
                    .prop('accessibilityRole', 'header')
                    .style({ fontSize: 20, fontWeight: '700', color: palette.text })
                    .children(name)
                : h.text
                    .prop('accessibilityRole', 'header')
                    .style({ fontSize: 13, color: palette.muted })
                    .children(notePath(state) ?? lastPart(h.props.target)),
              commented?.notebook === undefined || !/\.md$/i.test(commented.target)
                ? null
                : ReviewButton(h, owner, { pairingId: commented.pairingId, note: commented.target }),
              state.status === 'saved'
                ? Saved(h, owner, h.props, state.file, state.text, note, toggled)
                : Waiting(h, owner, h.props, state),
            ),
        ),
        bar,
      ),
      showsComments && comments !== null && state.status === 'saved'
        ? CommentSheet(
            h,
            owner,
            comments,
            plainContext(
              palette,
              diagramShown(owner),
              mentionsShown(owner, h.props.pairingId),
              wordsShown(owner, h.props.pairingId),
              pressIn(h.props.pairingId, state.file),
            ),
          )
        : null,
      ZoomView(h, owner, zoom, zoomWidth),
    )
  },
})
