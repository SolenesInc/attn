import * as Native from '@effect/ui-native/Native'
import { boardModule } from 'attn-phone-core/boards'
import { Schema } from 'effect'
import { Card } from './chat/Card'
import { absenceOf } from './itemList'
import { AppMessage, isOwnerMessage } from './model'
import { Owner } from './Owner'
import { Page, paletteOf } from './Page'
import { navigationOf } from './routes'
import { Empty, where } from './ui'

/** The Board of a home on a page of its own, to write and draw on. */
export const Board = Native.component({
  name: 'Board',
  props: Schema.Struct({
    pairingId: Schema.String,
    board: Schema.optional(Schema.String),
    name: Schema.optional(Schema.String),
    press: Schema.String,
  }),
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
    const { pairingId, board, name = '', press } = h.props
    const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
    if (home === undefined || !home.board) {
      const waits = home === undefined ? !owner.loaded : !home.listed
      const off = `The Board is off${home === undefined ? '' : ` on ${where(home.pairing)}`}.`
      return Page(
        h,
        owner,
        { back: '‹ Back' },
        Empty(h, palette, waits ? 'Connecting…' : off, waits ? '' : 'Turn it on in attn’s settings there.'),
      )
    }
    const away = absenceOf(home, 0, '', '')
    return Page(
      h,
      owner,
      { back: '‹ Back' },
      h.view.style({ flex: 1 }).children(
        away === null
          ? null
          : h.text
              .key('away')
              .prop('accessibilityRole', 'alert')
              .style({ paddingHorizontal: 16, paddingBottom: 8, fontSize: 13, color: palette.muted })
              .children(away.trim()),
        Card(h, {
          key: 'board',
          props: {
            pairingId,
            fills: true,
            changes: true,
            action: { press, action: board === undefined ? `new:${name}` : `open:${board}` },
            row: {
              _tag: 'card',
              id: 'board',
              entry: 0,
              module: boardModule,
              screen: 'board',
              subject: { hand: true, ...(board === undefined ? { new: true } : { board }) },
              text: 'Loading…',
            },
          },
        }),
      ),
      null,
      false,
    )
  },
})
