import * as Native from '@effect/ui-native/Native'
import { Schema } from 'effect'
import { Card } from './chat/Card'
import { absenceOf } from './itemList'
import { AppMessage, isOwnerMessage } from './model'
import { Owner } from './Owner'
import { Page, paletteOf } from './Page'
import { navigationOf } from './routes'

/** The Board of a home on a page of its own, to write and draw on by hand. */
export const Board = Native.component({
  name: 'Board',
  props: Schema.Struct({ pairingId: Schema.String }),
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
    return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
  },
  view: (h) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId } = h.props
    const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
    const note = home === undefined ? 'Connecting…' : absenceOf(home, 0, '', '')
    return Page(
      h,
      owner,
      { back: '‹ Back' },
      h.view.style({ flex: 1 }).children(
        note === null
          ? null
          : h.text
              .key('away')
              .prop('accessibilityRole', 'alert')
              .style({ paddingHorizontal: 16, paddingBottom: 8, fontSize: 13, color: palette.muted })
              .children(note.trim()),
        Card(h, {
          key: 'board',
          props: {
            pairingId,
            fills: true,
            changes: true,
            row: {
              _tag: 'card',
              id: 'board',
              entry: 0,
              module: 'draw',
              screen: 'board',
              subject: { hand: true },
              text: 'You cannot write by hand on this home’s Board yet. Pick the handwriting test home in Pairings or the Notebook tab.',
            },
          },
        }),
      ),
    )
  },
})
