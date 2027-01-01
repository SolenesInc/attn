import * as Native from '@effect/ui-native/Native'
import { broughtName } from 'attn-phone-core/files'
import { HomeGatewaySessionFileUse } from 'attn-phone-core/homeGateway/generated'
import { homeSessionFilesApi } from 'attn-phone-core/link'
import { sessionOf } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { Grouped, ItemList, Words, absenceOf, type WordsItem } from './itemList'
import { AppMessage, isOwnerMessage, type OpenSession, type SessionFilesListing } from './model'
import { SessionTitle } from './Reference'
import { Owner } from './Owner'
import { Page, pageScroll, paletteOf } from './Page'
import { mounted, navigationOf } from './routes'
import {
  FilesRead,
  ListSessionFiles,
  filesReadAfter,
  listsSessionFiles,
  sessionFilesOf,
} from './sessionFiles'
import { Line, Main, Row, Side, Title, waitedFor, type H, type Palette } from './ui'

type ListedFile = SessionFilesListing['files'][number]

type Item =
  | WordsItem
  | {
      readonly kind: 'file'
      readonly key: string
      readonly file: ListedFile
      readonly line: string
      readonly first: boolean
      readonly last: boolean
    }

const uses: Record<HomeGatewaySessionFileUse, string> = {
  [HomeGatewaySessionFileUse.Edited]: 'Edited',
  [HomeGatewaySessionFileUse.Shown]: 'Shown',
  [HomeGatewaySessionFileUse.Named]: 'Named',
  [HomeGatewaySessionFileUse.Unknown]: '',
}

const nameOf = (path: string) => broughtName(path) ?? path.slice(path.lastIndexOf('/') + 1)

const placeOf = (folder: string, path: string) => {
  if (broughtName(path) !== null) return ''
  const place = path.slice(0, path.lastIndexOf('/')) || '/'
  if (place === folder) return ''
  return folder !== '' && place.startsWith(`${folder}/`) ? place.slice(folder.length + 1) : place
}

const itemsOf = (listing: SessionFilesListing | undefined, waits: string | null): ReadonlyArray<Item> => {
  const said = (text: string): Item => ({ kind: 'said', key: 'said', text })
  if (listing === undefined) return waits === null ? [] : [said(waits)]
  const { folder, files, more, error } = listing
  const failed: ReadonlyArray<Item> = error === '' ? [] : [{ kind: 'failed', key: 'failed', text: error }]
  if (files.length === 0)
    return failed.length > 0 ? failed : [said('This session has shown or named no files yet.')]
  return [
    ...failed,
    ...files.map((file, index): Item => ({
      kind: 'file',
      key: file.path,
      file,
      line: [uses[file.how], placeOf(folder, file.path)].filter(Boolean).join(' · '),
      first: index === 0,
      last: index === files.length - 1,
    })),
    ...(more ? [said('The session showed more files than the phone lists. These are the latest.')] : []),
  ]
}

const ItemView = (h: H, palette: Palette, session: OpenSession, item: Item, now: number) => {
  if (item.kind !== 'file') return Words(h, palette, item, AppMessage.PressedRetrySessionFiles())
  const { file, line, first, last } = item
  const press = AppMessage.PressedFile({ ...session, target: file.path })
  return Grouped(h, palette, item.key, first, last).children(
    Row(h, palette, item.key, press, 'session-file').children(
      Main(h).children(
        Title(h, palette, palette.text, nameOf(file.path), false),
        line === '' ? null : Line(h, palette.muted, line).prop('numberOfLines', 1),
      ),
      Side(h).children(Line(h, palette.muted, waitedFor(file.at, now))),
    ),
  )
}

export const SessionFiles = Native.component({
  name: 'SessionFiles',
  props: Schema.Struct({ pairingId: Schema.String, sessionId: Schema.String }),
  model: Schema.Struct({ filesRead: FilesRead }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: () => ({ markdowns: [], diagrams: [], mentioned: [], ages: true }),
    },
  },
}).make({
  init: ($) => $.set({ filesRead: 'no' }).run(mounted),
  update: ($, message) => {
    const { pairingId, sessionId } = $.props
    const ask = ListSessionFiles.make({ pairingId, sessionId })
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const { read, asks } = filesReadAfter($.reads.owner, $.props, $.model.filesRead)
        if (read === $.model.filesRead) return $.model
        return asks ? $.evolve({ filesRead: read }).run(ask) : $.evolve({ filesRead: read })
      }
      case 'PressedRetrySessionFiles':
        return $.run(ask)
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  view: (h) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, sessionId } = h.props
    const session = { pairingId, sessionId }
    const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
    const listing = sessionFilesOf(owner, session)
    const open = sessionOf(home, sessionId)
    const away =
      home === undefined
        ? 'This phone is no longer paired with the home of this session.'
        : (absenceOf(
            home,
            homeSessionFilesApi,
            'list a session’s files on a phone',
            listing === undefined ? 'The list opens when it is back.' : 'This list is from before.',
          ) ?? (home.listed && open === undefined ? 'This session is gone.' : null))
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
              .children('Files'),
            open === undefined
              ? null
              : SessionTitle(
                  h,
                  open,
                  Line(h, palette.muted, open.crewMemberName ?? (open.title || open.id)).prop(
                    'numberOfLines',
                    1,
                  ),
                ),
            away === null ? null : Line(h, palette.muted, away).prop('testID', 'session-files-away'),
          ),
        ItemList(
          h,
          itemsOf(listing, away === null && listsSessionFiles(home) ? 'Loading…' : null),
          (item) => ItemView(h, palette, session, item, owner.now),
          pageScroll(h).prop('testID', 'session-files'),
          null,
        ),
      ),
    )
  },
})
