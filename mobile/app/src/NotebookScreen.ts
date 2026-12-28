import { Pressable, VirtualList } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { homeNotebookApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import { AppMessage, NotebookListing, isOwnerMessage, type NotebookEntry, type OwnerModel } from './model'
import { Owner, replyFailure } from './Owner'
import { Page, PairHint, PushNotes, pageScroll, paletteOf } from './Page'
import { Phone, type HomeCommand } from './Phone'
import { mounted, navigationOf } from './routes'
import {
  Alert,
  Chevron,
  Line,
  Main,
  QuietButton,
  Row,
  Side,
  Title,
  waitedFor,
  where,
  type Content,
  type H,
  type Scroll,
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

const nameOf = (path: string) => path.slice(path.lastIndexOf('/') + 1)
export const noteName = (path: string) => nameOf(path).replace(/\.(md|attndoc)$/i, '')

const shownHome = (owner: OwnerModel): Home | undefined =>
  owner.homes.find(({ pairing }) => pairing.id === owner.notebookOf) ?? owner.homes[0]

const homeOf = (owner: OwnerModel, pairingId: string) =>
  owner.homes.find(({ pairing }) => pairing.id === pairingId)

const isServed = (home: Home | undefined) => home?.status === 'online' && home.api >= homeNotebookApi

const absence = (home: Home, shows: boolean): string | null => {
  const name = where(home.pairing)
  if (home.api > 0 && home.api < homeNotebookApi)
    return `attn on ${name} is too old to show its Notebook on a phone. Update it to the latest attn.`
  if (home.status === 'online') return null
  const status = {
    connecting: `Connecting to ${name}…`,
    home_offline: `${name} is offline.`,
    unreachable: `Can’t reach ${name}.`,
    closed: [`${name} closed the connection.`, home.reason].filter(Boolean).join(' '),
  }[home.status]
  return shows ? `${status} This list is from before.` : `${status} The Notebook opens when it is back.`
}

type Item =
  | { readonly kind: 'heading'; readonly key: string; readonly text: string }
  | { readonly kind: 'said'; readonly key: string; readonly text: string }
  | { readonly kind: 'failed'; readonly key: string; readonly text: string }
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

const ItemView = (h: H, palette: Palette, pairingId: string, item: Item, now: number) => {
  switch (item.kind) {
    case 'heading':
      return h.view
        .key(item.key)
        .style({ paddingTop: 18, paddingBottom: 6 })
        .children(
          h.text
            .prop('accessibilityRole', 'header')
            .style({
              marginHorizontal: 4,
              fontSize: 13,
              fontWeight: '600',
              letterSpacing: 0.5,
              color: palette.muted,
            })
            .children(item.text.toUpperCase()),
        )
    case 'said':
      return h.view
        .key(item.key)
        .style({ marginHorizontal: 4, paddingVertical: 12 })
        .children(h.text.style({ fontSize: 14, lineHeight: 20, color: palette.muted }).children(item.text))
    case 'failed':
      return h.view
        .key(item.key)
        .style({ marginHorizontal: 4, paddingVertical: 12, gap: 12 })
        .children(
          Alert(h, palette, item.text),
          QuietButton(h, palette, 'Try again', AppMessage.PressedRetryNotebook()),
        )
    case 'entry': {
      const { entry, line, first, last } = item
      const press = entry.isFolder
        ? AppMessage.PressedNotebookFolder({ pairingId, folder: entry.path })
        : AppMessage.PressedFile({ pairingId, target: entry.path, notebook: '' })
      return h.view
        .key(item.key)
        .style({
          backgroundColor: palette.surface,
          overflow: 'hidden',
          borderTopLeftRadius: first ? 12 : 0,
          borderTopRightRadius: first ? 12 : 0,
          borderBottomLeftRadius: last ? 12 : 0,
          borderBottomRightRadius: last ? 12 : 0,
        })
        .children(
          Row(h, palette, item.key, press, entry.isFolder ? 'notebook-folder' : 'notebook-file').children(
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
  }
}

// A row of two lines, the most common one.
const rowSize = 62

const Items = (
  h: H,
  owner: OwnerModel,
  pairingId: string,
  items: ReadonlyArray<Item>,
  scroll: Scroll,
  header: Content,
) =>
  VirtualList(h, {
    key: 'items',
    props: {
      keys: items.map(({ key }) => key),
      itemSize: rowSize,
      initialCount: 24,
    },
    view: (list) =>
      list.list(scroll).children(
        header,
        ...list.items.map((index) =>
          list.item({
            element: ItemView(h, paletteOf(owner), pairingId, items[index]!, owner.now),
            index,
          }),
        ),
      ),
  })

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

const Search = (h: H, palette: Palette, words: string) =>
  h.input
    .key('search')
    .value(words)
    .placeholder('Search notes by name')
    .prop('accessibilityLabel', 'Search notes by name')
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

const Unsent = (h: H, owner: OwnerModel, palette: Palette, home: Home) => {
  const { id, homeName } = home.pairing
  const unsent = owner.comments.filter(
    ({ file, refusal }) =>
      file.pairingId === id && file.notebook !== undefined && (refusal !== '' || home.status !== 'online'),
  )
  return unsent.length === 0
    ? null
    : h.view
        .key('unsent')
        .style({ gap: 10, marginHorizontal: 4 })
        .children(
          ...unsent.map(({ id: comment, file, refusal }) =>
            Pressable(h, { onPress: AppMessage.PressedFile(file), props: { pressedStyle: { opacity: 0.5 } } })
              .key(comment)
              .prop('testID', 'notebook-unsent')
              .prop('accessibilityRole', 'button')
              .children(
                h.text
                  .style({
                    fontSize: 14,
                    lineHeight: 20,
                    color: refusal === '' ? palette.muted : palette.error,
                  })
                  .children(
                    refusal === ''
                      ? `A comment on ${noteName(file.target)} is sent when ${homeName} is back.`
                      : `A comment on ${noteName(file.target)} was not sent. Open the note to send it again.`,
                  ),
              ),
          ),
        )
}

export const Notebook = Native.component({
  name: 'Notebook',
  model: Schema.Struct({
    /** The pairing that the lists were last asked of while its home could answer. */
    servedOf: Schema.NullOr(Schema.String),
    words: Schema.String,
    recent: Listed,
    folder: Listed,
    found: Listed,
  }),
  message: AppMessage,
  reads: {
    owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner(), report: () => visuals },
  },
}).make({
  init: ($) => $.set({ servedOf: null, words: '', recent: null, folder: null, found: null }).run(mounted),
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
      case 'ChangedOwner':
        if (served === model.servedOf) return model
        return served === null
          ? $.evolve({ servedOf: null })
          : $.evolve({ servedOf: served }).run(...asks(served))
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
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : model
      }
    }
  },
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
    const items =
      words === ''
        ? [
            ...section(
              'recent',
              'Recent',
              recent && latest(recent),
              waits,
              'This Notebook has no notes yet.',
              '',
              lineAnywhere,
            ),
            ...folderItems(folder, waits, 'Folders and files'),
          ]
        : section(
            'found',
            null,
            found,
            away === null ? 'Searching…' : null,
            `No note has “${found?.asked}” in its name.`,
            'More notes match. Add a word to find the one you want.',
            lineAnywhere,
          )
    return Page(
      h,
      owner,
      { title: 'Notebook' },
      h.view.style({ flex: 1 }).children(
        h.view
          .key('top')
          .style({ paddingHorizontal: 16, paddingBottom: 8, gap: 10 })
          .children(
            Choices(h, owner, palette, id),
            Search(h, palette, model.words),
            away === null ? null : Line(h, palette.muted, away).key('away').prop('testID', 'notebook-away'),
            Unsent(h, owner, palette, home),
          ),
        Items(h, owner, id, items, pageScroll(h).prop('testID', 'notebook'), notes),
      ),
    )
  },
})

const latestShown = 10

const latest = (recent: NotebookListing): NotebookListing => ({
  ...recent,
  entries: recent.entries.slice(0, latestShown),
  more: false,
})

export const NotebookFolder = Native.component({
  name: 'NotebookFolder',
  props: Schema.Struct({ pairingId: Schema.String, folder: Schema.String }),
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
        const go = navigationOf(message)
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
        Items(
          h,
          owner,
          pairingId,
          folderItems(listed, away === null ? 'Loading…' : null, null),
          pageScroll(h).prop('testID', 'notebook'),
          null,
        ),
      ),
    )
  },
})
