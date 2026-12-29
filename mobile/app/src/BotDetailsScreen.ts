import { KeyboardAvoidingView } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { Schema } from 'effect'
import { BotTop } from './Bots'
import { Card } from './chat/Card'
import { absenceOf } from './itemList'
import { AppMessage, isOwnerMessage } from './model'
import { Owner } from './Owner'
import { Page } from './Page'
import { navigationOf } from './routes'
import { Empty, chatDark, chatLight, dark, light } from './ui'

/** What a bot is for, what it does and who works for it, as its home's page of the bot draws it. */
export const BotDetails = Native.component({
  name: 'BotDetails',
  props: Schema.Struct({
    pairingId: Schema.String,
    bot: Schema.String,
    tab: Schema.optional(Schema.String),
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
    const { pairingId, bot, tab } = h.props
    const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
    const session = home?.sessions.find((each) => each.bot === bot)
    if (home === undefined || session === undefined) {
      const waits = home === undefined ? !owner.loaded : !home.listed
      return Page(
        h,
        owner,
        { back: '‹ Back' },
        Empty(h, owner.dark ? dark : light, waits ? 'Connecting…' : 'This bot is gone.', ''),
      )
    }
    const palette = owner.dark ? chatDark : chatLight
    const live = home.status === 'online'
    const away = absenceOf(home, 0, '', '')
    return KeyboardAvoidingView(h, {
      view: (avoiding) =>
        avoiding
          .root(h.view.prop('testID', 'bot-details').style({ flex: 1, backgroundColor: palette.page }))
          .children(
            BotTop(h, palette, { session, live, question: null, under: null }, []),
            away === null
              ? null
              : h.text
                  .key('away')
                  .prop('accessibilityRole', 'alert')
                  .style({ paddingHorizontal: 16, paddingTop: 12, fontSize: 13, color: palette.muted })
                  .children(away.trim()),
            Card(h, {
              key: 'page',
              props: {
                pairingId,
                fills: true,
                row: {
                  _tag: 'card',
                  id: 'page',
                  entry: 0,
                  module: 'bots',
                  screen: 'page',
                  subject: { bot, ...(tab === undefined ? {} : { tab }) },
                  text: 'Loading…',
                },
              },
            }),
          ),
    })
  },
})
