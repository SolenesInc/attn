import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import { boardData, boardModule, boardsIn, pathsOf } from 'attn-phone-core/boards'
import { homeNotebookApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema, Stream } from 'effect'
import {
  AppMessage,
  Board,
  BoardsOf,
  NotebookListing,
  isOwnerMessage,
  type NotebookEntry,
  type OwnerModel,
} from './model'
import { Owner, replyFailure } from './Owner'
import { Page, PairHint, PushNotes, pageScroll, paletteOf } from './Page'
import { Phone, type HomeCommand } from './Phone'
import { UnsentComments } from './CommentBar'
import { Grouped, ItemList, Words, absenceOf, type WordsItem } from './itemList'
import { ListPlace, listNavigationOf, mounted, opensBeside } from './routes'
import {
  Alert,
  Chevron,
  Field,
  Line,
  Main,
  QuietButton,
  Row,
  Side,
  Title,
  waitedFor,
  where,
  type H,
  type Palette,
} from './ui'

const AskedArgs = { pairingId: Schema.String, asked: Schema.String }

const listing = (pairingId: string, asked: string, command: HomeCommand) =>
  Effect.gen(function* () {
    const phone = yield* Phone
    const failed = (error: string): NotebookListing => ({ pairingId, asked, entries: [], more: false, error })
    return yield* phone.request(pairingId, command).pipe(
      Effect.match({
        onFailure: ({ message }) => failed(message),
        onSuccess: (reply): NotebookListing =>
          reply.event !== 'notebook_result'
            ? failed(replyFailure(reply.event))
            : reply.error
              ? failed(reply.error)
              : {
                  pairingId,
                  asked,
                  more: reply.more,
                  error: '',
                  entries: reply.entries.map((entry) => ({
                    path: entry.path,
                    isFolder: entry.is_folder,
                    title: entry.title ?? '',
                    changedAt: entry.changed_at?.getTime() ?? null,
                  })),
                },
      }),
    )
  })

export class ListNotebookFolder extends Command.Service<ListNotebookFolder>()('attn/ListNotebookFolder', {
  args: AskedArgs,
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, asked }) =>
          listing(pairingId, asked, { cmd: 'notebook_folder', folder: asked }).pipe(
            Effect.map((listing) => AppMessage.ListedNotebookFolder({ listing })),
            Effect.provideService(Phone, phone),
          ),
    ),
  )
}

export class FindNotes extends Command.Service<FindNotes>()('attn/FindNotes', {
  args: { ...AskedArgs, typing: Schema.Boolean },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, asked, typing }) =>
          Effect.sleep(typing ? '250 millis' : 0).pipe(
            Effect.andThen(listing(pairingId, asked, { cmd: 'notebook_notes', words: asked })),
            Effect.map((listing) => AppMessage.FoundNotes({ listing })),
            Effect.provideService(Phone, phone),
          ),
    ),
  )
}

/** Writes one place of the Board's data, or removes it with no value, and says why it did not. */
const writeBoard = (
  phone: typeof Phone.Service,
  pairingId: string,
  path: ReadonlyArray<string>,
  value?: string,
) =>
  phone
    .request(pairingId, {
      cmd: 'module_write',
      module: boardModule,
      path,
      ...(value === undefined ? {} : { value }),
    })
    .pipe(
      Effect.match({
        onFailure: ({ message }) => message,
        onSuccess: (reply) => {
          if (reply.event !== 'module_result') return replyFailure(reply.event)
          return reply.outcome === 'ok' ? '' : (reply.reason ?? 'attn did not say why.')
        },
      }),
    )

export class RenameBoard extends Command.Service<RenameBoard>()('attn/RenameBoard', {
  args: { pairingId: Schema.String, board: Schema.String, name: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, board, name }) =>
          writeBoard(phone, pairingId, ['boards', board, 'name'], name).pipe(
            Effect.map((why) =>
              AppMessage.EndedBoardChange({ board, error: why === '' ? '' : `Not renamed: ${why}` }),
            ),
          ),
    ),
  )
}

/** Deletes a board with all its pages, once the person has agreed. */
export class DeleteBoard extends Command.Service<DeleteBoard>()('attn/DeleteBoard', {
  args: { pairingId: Schema.String, board: Board },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, board }) =>
          Effect.gen(function* () {
            const ended = (error: string) => AppMessage.EndedBoardChange({ board: board.id, error })
            const count = board.pages.length
            const all =
              count === 1 ? 'its page and everything on it' : `its ${count} pages and everything on them`
            const agreed = yield* phone.confirm({
              title: `Delete “${board.name}”?`,
              lead: `Deletes ${all}. This cannot be undone.`,
              yes: 'Delete board',
            })
            if (!agreed) return ended('')
            const [itself, ...rest] = pathsOf(board)
            const why = yield* writeBoard(phone, pairingId, itself!)
            if (why !== '') return ended(`“${board.name}” was not deleted: ${why}`)
            const left = yield* Effect.forEach(rest, (path) => writeBoard(phone, pairingId, path))
            const stayed = left.find((why) => why !== '')
            return ended(
              stayed === undefined
                ? ''
                : `“${board.name}” is deleted, but some of its data stayed: ${stayed}`,
            )
          }),
    ),
  )
}

const nameOf = (path: string) => path.slice(path.lastIndexOf('/') + 1)
const noteName = (path: string) => nameOf(path).replace(/\.(md|attndoc)$/i, '')

const shownHome = (owner: OwnerModel): Home | undefined =>
  owner.homes.find(({ pairing }) => pairing.id === owner.notebookOf) ?? owner.homes[0]

const homeOf = (owner: OwnerModel, pairingId: string) =>
  owner.homes.find(({ pairing }) => pairing.id === pairingId)

const isServed = (home: Home | undefined) => home?.status === 'online' && home.api >= homeNotebookApi

const absence = (home: Home, shows: boolean) =>
  absenceOf(
    home,
    homeNotebookApi,
    'show its Notebook on a phone',
    shows ? 'This list is from before.' : 'The Notebook opens when it is back.',
  )

type Item =
  | WordsItem
  | {
      readonly kind: 'board'
      readonly key: string
      readonly board: Board
      readonly first: boolean
      readonly last: boolean
      /** Whether its options can open: not while the home is away. */
      readonly changes: boolean
      /** The name that the person types for it, or null while they only see its options. None while those are closed. */
      readonly edited?: string | null
    }
  | { readonly kind: 'board-error'; readonly key: string; readonly text: string }
  | { readonly kind: 'more-boards'; readonly key: string; readonly count: number }
  | {
      readonly kind: 'entry'
      readonly key: string
      readonly entry: NotebookEntry
      readonly line: string
      readonly first: boolean
      readonly last: boolean
    }

const section = (
  name: string,
  heading: string | null,
  shown: NotebookListing | null,
  waits: string | null,
  empty: string,
  more: string,
  line: (entry: NotebookEntry) => string,
): ReadonlyArray<Item> => {
  const said = (text: string): Item => ({ kind: 'said', key: `${name}/said`, text })
  if (shown === null && waits === null) return []
  const head: ReadonlyArray<Item> =
    heading === null ? [] : [{ kind: 'heading', key: `${name}/heading`, text: heading }]
  if (shown === null) return [...head, said(waits!)]
  if (shown.error !== '') return [...head, { kind: 'failed', key: `${name}/failed`, text: shown.error }]
  if (shown.entries.length === 0) return [...head, said(empty)]
  return [
    ...head,
    ...shown.entries.map((entry, index): Item => ({
      kind: 'entry',
      key: `${name}/${entry.path}`,
      entry,
      line: line(entry),
      first: index === 0,
      last: index === shown.entries.length - 1,
    })),
    ...(shown.more ? [said(more)] : []),
  ]
}

const titleOf = ({ path, title, isFolder }: NotebookEntry) =>
  isFolder ? nameOf(path) : title || noteName(path)

const lineInFolder = (entry: NotebookEntry) =>
  entry.isFolder || titleOf(entry) === noteName(entry.path) ? '' : nameOf(entry.path)

const lineAnywhere = (entry: NotebookEntry) => (entry.path.includes('/') ? entry.path : lineInFolder(entry))

const folderItems = (shown: NotebookListing | null, waits: string | null, heading: string | null) =>
  section(
    'folder',
    heading,
    shown,
    waits,
    'This folder is empty.',
    'This folder holds more than the phone lists. Search for the rest from the Notebook tab.',
    lineInFolder,
  )

const boardsShown = 3

/** The board whose options are open, and the name that the person types for it. */
const EditedBoard = Schema.NullOr(Schema.Struct({ board: Schema.String, name: Schema.NullOr(Schema.String) }))

const boardItems = (
  boards: ReadonlyArray<Board> | null,
  showsAll: boolean,
  waits: string | null,
  edited: typeof EditedBoard.Type,
  error: string,
): ReadonlyArray<Item> => {
  const heading: Item = { kind: 'heading', key: 'boards/heading', text: 'Boards' }
  const failed: ReadonlyArray<Item> =
    error === '' ? [] : [{ kind: 'board-error', key: 'boards/error', text: error }]
  if (boards === null)
    return waits === null ? [] : [heading, { kind: 'said', key: 'boards/said', text: waits }]
  if (boards.length === 0) return failed.length === 0 ? [] : [heading, ...failed]
  const shown = showsAll ? boards : boards.slice(0, boardsShown)
  const hidden = boards.length - shown.length
  return [
    heading,
    ...failed,
    ...shown.map((board, index): Item => ({
      kind: 'board',
      key: `boards/${board.id}`,
      board,
      first: index === 0,
      last: index === shown.length - 1 && hidden === 0,
      changes: waits !== null,
      ...(waits !== null && edited?.board === board.id ? { edited: edited.name } : {}),
    })),
    ...(hidden === 0 ? [] : [{ kind: 'more-boards', key: 'boards/more', count: boards.length } as const]),
  ]
}

const boardsOf = (pairingId: string) =>
  Subscription.make('boards', [pairingId], () =>
    Stream.unwrap(Effect.map(Phone, (phone) => phone.readModuleData(pairingId, boardModule, boardData))).pipe(
      Stream.map((data) =>
        AppMessage.ChangedBoards({ pairingId, boards: data === null ? null : boardsIn(data) }),
      ),
    ),
  )

/** The button at the end of a board's row that shows or hides what can be done to it. */
const BoardOptions = (h: H, palette: Palette, { id, name }: Board, changes: boolean, isOpen: boolean) =>
  Pressable(h, {
    onPress: AppMessage.PressedBoardOptions({ board: id }),
    props: { disabled: !changes, pressedStyle: { opacity: 0.5 } },
  })
    .key('more')
    .prop('testID', 'notebook-board-options')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', `Options of ${name}`)
    .prop('accessibilityState', { disabled: !changes, expanded: isOpen })
    .style({
      position: 'absolute',
      top: 0,
      right: 0,
      bottom: 0,
      width: 52,
      alignItems: 'center',
      justifyContent: 'center',
      opacity: changes ? 1 : 0.4,
    })
    .children(h.text.style({ fontSize: 20, fontWeight: '700', color: palette.muted }).children('⋯'))

const ItemView = (h: H, palette: Palette, pairingId: string, item: Item, now: number, place: ListPlace) => {
  switch (item.kind) {
    case 'entry': {
      const { entry, line, first, last } = item
      const press = entry.isFolder
        ? AppMessage.PressedNotebookFolder({ pairingId, folder: entry.path })
        : AppMessage.PressedFile({ pairingId, target: entry.path, notebook: '' })
      return Grouped(h, palette, item.key, first, last).children(
        Row(
          h,
          palette,
          item.key,
          press,
          entry.isFolder ? 'notebook-folder' : 'notebook-file',
          opensBeside(press, place),
        ).children(
          Main(h).children(
            Title(h, palette, palette.text, titleOf(entry), false),
            line === '' ? null : Line(h, palette.muted, line).prop('numberOfLines', 1),
          ),
          Side(h).children(
            entry.isFolder
              ? Chevron(h, palette)
              : entry.changedAt === null
                ? null
                : Line(h, palette.muted, waitedFor(entry.changedAt, now)),
          ),
        ),
      )
    }
    case 'board': {
      const { board, first, last, changes, edited } = item
      const press = AppMessage.PressedBoard({ pairingId, board: board.id })
      return Grouped(h, palette, item.key, first, last).children(
        h.view.key('row').children(
          Row(h, palette, item.key, press, 'notebook-board')
            .style({ paddingRight: 56 })
            .children(
              Main(h).children(Title(h, palette, palette.text, board.name, false)),
              Side(h).children(
                board.usedAt === null ? null : Line(h, palette.muted, waitedFor(board.usedAt, now)),
              ),
            ),
          BoardOptions(h, palette, board, changes, edited !== undefined),
        ),
        edited === undefined
          ? null
          : edited === null
            ? h.view
                .key('options')
                .style({ flexDirection: 'row', gap: 28, paddingVertical: 14, paddingHorizontal: 14 })
                .children(
                  QuietButton(h, palette, 'Rename', AppMessage.PressedRenameBoard({ name: board.name })),
                  QuietButton(h, palette, 'Delete', AppMessage.PressedDeleteBoard({ board })),
                )
            : h.view
                .key('naming')
                .style({ gap: 14, paddingVertical: 14, paddingHorizontal: 14 })
                .children(
                  Field(h, palette, {
                    label: 'Name of the board',
                    placeholder: board.name,
                    value: edited,
                    disabled: false,
                    lines: 1,
                    onInput: (value) => AppMessage.TypedBoardName({ value }),
                  })
                    .prop('autoFocus', true)
                    .prop('returnKeyType', 'done')
                    .on('submit', () => AppMessage.PressedSaveBoardName()),
                  h.view
                    .style({ flexDirection: 'row', gap: 28 })
                    .children(
                      QuietButton(
                        h,
                        palette,
                        'Save',
                        AppMessage.PressedSaveBoardName(),
                        edited.trim() === '',
                      ),
                      QuietButton(h, palette, 'Cancel', AppMessage.PressedBoardOptions({ board: board.id })),
                    ),
                ),
      )
    }
    case 'board-error':
      return h.view
        .key(item.key)
        .style({ marginHorizontal: 4, paddingBottom: 12 })
        .children(Alert(h, palette, item.text))
    case 'more-boards':
      return Grouped(h, palette, item.key, false, true).children(
        Row(h, palette, item.key, AppMessage.PressedAllBoards(), 'notebook-more-boards').children(
          Main(h).children(Line(h, palette.accent, `Show all ${item.count} boards`)),
        ),
      )
    default:
      return Words(h, palette, item, AppMessage.PressedRetryNotebook())
  }
}

const ofPairing = (shown: NotebookListing | null, pairingId: string) =>
  shown?.pairingId === pairingId ? shown : null

const Listed = Schema.NullOr(NotebookListing)

const visuals = { markdowns: [], diagrams: [], mentioned: [], ages: true }

const Choices = (h: H, owner: OwnerModel, palette: Palette, chosen: string) =>
  owner.homes.length < 2
    ? null
    : h.view
        .key('choices')
        .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 8 })
        .children(
          ...owner.homes.map(({ pairing }) => {
            const on = pairing.id === chosen
            return Pressable(h, { onPress: AppMessage.ChoseNotebook({ pairingId: pairing.id }) })
              .key(pairing.id)
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', where(pairing))
              .prop('accessibilityState', { selected: on })
              .style({
                paddingHorizontal: 12,
                paddingVertical: 8,
                borderRadius: 999,
                borderWidth: 1,
                borderColor: on ? palette.accent : palette.line,
                backgroundColor: palette.surface,
              })
              .children(
                h.text
                  .style({ fontSize: 14, fontWeight: '600', color: on ? palette.accent : palette.muted })
                  .children(where(pairing)),
              )
          }),
        )

/** Opens an empty board at once. */
const NewButton = (h: H, palette: Palette, onPress: AppMessage, disabled: boolean) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { backgroundColor: palette.line } } })
    .key('new')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', 'New')
    .prop('accessibilityState', { disabled })
    .style({
      minHeight: 44,
      alignItems: 'center',
      justifyContent: 'center',
      borderRadius: 12,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
      opacity: disabled ? 0.5 : 1,
    })
    .children(h.text.style({ fontSize: 15, fontWeight: '600', color: palette.accent }).children('+ New'))

const searches = (boards: boolean) => (boards ? 'Search notes and boards by name' : 'Search notes by name')

const Search = (h: H, palette: Palette, words: string, boards: boolean) =>
  h.input
    .key('search')
    .value(words)
    .placeholder(searches(boards))
    .prop('accessibilityLabel', searches(boards))
    .prop('placeholderTextColor', palette.muted)
    .prop('autoCapitalize', 'none')
    .prop('autoCorrect', false)
    .prop('returnKeyType', 'search')
    .prop('clearButtonMode', 'while-editing')
    .style({
      minHeight: 44,
      paddingHorizontal: 12,
      paddingVertical: 0,
      borderRadius: 12,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
      fontSize: 16,
      color: palette.text,
    })
    .on('input', ({ value }) => AppMessage.ChangedNoteSearch({ value }))

export const Notebook = Native.component({
  name: 'Notebook',
  props: Schema.Struct({ place: ListPlace }),
  model: Schema.Struct({
    /** The pairing that the lists were last asked of while its home could answer. */
    servedOf: Schema.NullOr(Schema.String),
    words: Schema.String,
    recent: Listed,
    folder: Listed,
    found: Listed,
    /** The pairing whose boards the list shows, or none while its Board is off. */
    boardsOf: Schema.NullOr(Schema.String),
    boards: Schema.NullOr(Schema.Struct(BoardsOf)),
    showsAllBoards: Schema.Boolean,
    editedBoard: EditedBoard,
    /** Why the last rename or deletion of a board was not all done, until the next one starts. */
    boardError: Schema.String,
  }),
  message: AppMessage,
  reads: {
    owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner(), report: () => visuals },
  },
}).make({
  init: ($) =>
    $.set({
      servedOf: null,
      words: '',
      recent: null,
      folder: null,
      found: null,
      boardsOf: null,
      boards: null,
      showsAllBoards: false,
      editedBoard: null,
      boardError: '',
    }).run(mounted),
  update: ($, message) => {
    const { model } = $
    const home = shownHome($.reads.owner)
    const served = isServed(home) ? home!.pairing.id : null
    const words = model.words.trim()
    const asks = (pairingId: string) => [
      ListNotebookFolder.make({ pairingId, asked: '' }),
      FindNotes.make({ pairingId, asked: words, typing: false }),
    ]
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const boardsOf = home?.board ? home.pairing.id : null
        const next = $.evolve({
          servedOf: served,
          ...(boardsOf === model.boardsOf
            ? {}
            : { boardsOf, showsAllBoards: false, editedBoard: null, boardError: '' }),
        })
        return served === model.servedOf || served === null ? next : next.run(...asks(served))
      }
      case 'ChangedBoards':
        return $.evolve({ boards: { pairingId: message.pairingId, boards: message.boards } })
      case 'PressedAllBoards':
        return $.evolve({ showsAllBoards: true })
      case 'PressedBoardOptions': {
        const { board } = message
        const closes = model.editedBoard?.board === board
        return $.evolve({ editedBoard: closes ? null : { board, name: null }, boardError: '' })
      }
      case 'PressedRenameBoard':
        return model.editedBoard === null
          ? model
          : $.evolve({ editedBoard: { ...model.editedBoard, name: message.name } })
      case 'TypedBoardName':
        return model.editedBoard === null
          ? model
          : $.evolve({ editedBoard: { ...model.editedBoard, name: message.value } })
      case 'PressedSaveBoardName': {
        const name = model.editedBoard?.name?.trim() ?? ''
        const board = model.boards?.boards?.find(({ id }) => id === model.editedBoard?.board)
        if (name === '' || board === undefined || model.boardsOf === null) return model
        const next = $.evolve({ editedBoard: null, boardError: '' })
        return name === board.name
          ? next
          : next.run(RenameBoard.make({ pairingId: model.boardsOf, board: board.id, name }))
      }
      case 'PressedDeleteBoard':
        return model.boardsOf === null
          ? model
          : $.evolve({ boardError: '' }).run(
              DeleteBoard.make({ pairingId: model.boardsOf, board: message.board }),
            )
      case 'EndedBoardChange':
        return $.evolve({
          boardError: message.error,
          editedBoard: model.editedBoard?.board === message.board ? null : model.editedBoard,
        })
      case 'PressedRetryNotebook':
        return served === null
          ? model
          : $.evolve({ recent: null, folder: null, found: null }).run(...asks(served))
      case 'ListedNotebookFolder':
        return message.listing.pairingId === home?.pairing.id ? $.evolve({ folder: message.listing }) : model
      case 'FoundNotes':
        if (message.listing.pairingId !== home?.pairing.id) return model
        return $.evolve(
          message.listing.asked === '' ? { recent: message.listing } : { found: message.listing },
        )
      case 'ChangedNoteSearch': {
        const sought = message.value.trim()
        const next = $.evolve({
          words: message.value,
          ...(sought === '' || served === null ? { found: null } : {}),
        })
        return served === null || sought === words
          ? next
          : next.run(FindNotes.make({ pairingId: served, asked: sought, typing: sought !== '' }))
      }
      default: {
        const go = listNavigationOf(message, $.props.place)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : model
      }
    }
  },
  subscriptions: ({ model }) => [model.boardsOf !== null && boardsOf(model.boardsOf)],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const home = shownHome(owner)
    const notes = PushNotes(h, owner, palette)
    if (!owner.loaded || home === undefined)
      return Page(
        h,
        owner,
        { title: 'Notebook' },
        pageScroll(h).children(notes, owner.loaded ? PairHint(h, owner, palette) : null),
      )
    const { id } = home.pairing
    const words = model.words.trim()
    const recent = ofPairing(model.recent, id)
    const folder = ofPairing(model.folder, id)
    const found = ofPairing(model.found, id)
    const away = absence(home, recent !== null || folder !== null)
    const waits = away === null ? 'Loading…' : null
    const boards = model.boards?.pairingId === id ? model.boards.boards : null
    const named = home.board && words !== '' ? boardsNamed(boards ?? [], words) : []
    const items =
      words === ''
        ? [
            ...(home.board
              ? boardItems(boards, model.showsAllBoards, waits, model.editedBoard, model.boardError)
              : []),
            ...section(
              'recent',
              'Recent notes',
              recent && latest(recent),
              waits,
              'This Notebook has no notes yet.',
              '',
              lineAnywhere,
            ),
            ...folderItems(folder, waits, 'Folders and files'),
          ]
        : [
            ...(home.board ? boardItems(named, true, waits, model.editedBoard, model.boardError) : []),
            ...section(
              'found',
              named.length === 0 ? null : 'Notes',
              found,
              away === null ? 'Searching…' : null,
              `No note has “${found?.asked}” in its name.`,
              'More notes match. Add a word to find the one you want.',
              lineAnywhere,
            ),
          ]
    return Page(
      h,
      owner,
      { title: 'Notebook' },
      h.view.style({ flex: 1 }).children(
        h.view
          .key('top')
          .style({ paddingHorizontal: 16, paddingBottom: 8, gap: 10 })
          .children(
            home.board
              ? NewButton(h, palette, AppMessage.PressedNewBoard({ pairingId: id }), away !== null)
              : null,
            Choices(h, owner, palette, id),
            Search(h, palette, model.words, home.board),
            away === null ? null : Line(h, palette.muted, away).key('away').prop('testID', 'notebook-away'),
            UnsentComments(h, owner, palette, [home], ({ notebook }) => notebook !== undefined),
          ),
        ItemList(
          h,
          items,
          (item) => ItemView(h, palette, id, item, owner.now, h.props.place),
          pageScroll(h).prop('testID', 'notebook'),
          notes,
        ),
      ),
    )
  },
})

/** The boards with every one of `words` in their name. */
const boardsNamed = (boards: ReadonlyArray<Board>, words: string) => {
  const sought = words.toLowerCase().split(/\s+/)
  return boards.filter(({ name }) => sought.every((word) => name.toLowerCase().includes(word)))
}

const latestShown = 10

const latest = (recent: NotebookListing): NotebookListing => ({
  ...recent,
  entries: recent.entries.slice(0, latestShown),
  more: false,
})

export const NotebookFolder = Native.component({
  name: 'NotebookFolder',
  props: Schema.Struct({ pairingId: Schema.String, folder: Schema.String, place: ListPlace }),
  model: Schema.Struct({ served: Schema.Boolean, listed: Listed }),
  message: AppMessage,
  reads: {
    owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner(), report: () => visuals },
  },
}).make({
  init: ($) => $.set({ served: false, listed: null }).run(mounted),
  update: ($, message) => {
    const { pairingId, folder } = $.props
    const ask = ListNotebookFolder.make({ pairingId, asked: folder })
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const served = isServed(homeOf($.reads.owner, pairingId))
        if (served === $.model.served) return $.model
        return served ? $.evolve({ served }).run(ask) : $.evolve({ served })
      }
      case 'PressedRetryNotebook':
        return $.model.served ? $.evolve({ listed: null }).run(ask) : $.model
      case 'ListedNotebookFolder':
        return $.evolve({ listed: message.listing })
      default: {
        const go = listNavigationOf(message, $.props.place)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  view: (h, { listed }) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, folder } = h.props
    const home = homeOf(owner, pairingId)
    const away =
      home === undefined
        ? 'This phone is no longer paired with the home of this Notebook.'
        : absence(home, listed !== null)
    return Page(
      h,
      owner,
      { back: '‹ Back' },
      h.view.style({ flex: 1 }).children(
        h.view
          .key('top')
          .style({ paddingHorizontal: 16, paddingBottom: 8, gap: 4 })
          .children(
            h.text
              .prop('accessibilityRole', 'header')
              .style({ fontSize: 20, fontWeight: '700', color: palette.text })
              .children(nameOf(folder)),
            folder.includes('/') ? Line(h, palette.muted, folder) : null,
            away === null ? null : Line(h, palette.muted, away).prop('testID', 'notebook-away'),
          ),
        ItemList(
          h,
          folderItems(listed, away === null ? 'Loading…' : null, null),
          (item) => ItemView(h, palette, pairingId, item, owner.now, h.props.place),
          pageScroll(h).prop('testID', 'notebook'),
          null,
        ),
      ),
    )
  },
})
