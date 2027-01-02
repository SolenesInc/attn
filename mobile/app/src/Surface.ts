import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { Image, Pan, Pressable, type Gesture } from '@effect/ui-native/kit'
import * as Command from '@effect/ui/Command'
import * as Renderer from '@effect/ui/Renderer'
import * as Subscription from '@effect/ui/Subscription'
import { shownBySurface } from 'attn-phone-core/moduleCards'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeSurfacesApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import {
  answersAround,
  checkedIn,
  checking,
  draftedIds,
  holding,
  labelOf,
  moved,
  pickedIn,
  picking,
  refusalOf,
  sendOf,
  stepIn,
  stepping,
  typedIn,
  typing,
  type Draft,
  type StepMove,
  type SurfaceEvent,
  type Verdict,
} from 'attn-phone-core/surface/answers'
import type { SurfaceKind, SurfaceKinds } from 'attn-phone-core/surface/kinds.generated'
import { dropAt, edgeAt, type Box, type Drop, type Places } from 'attn-phone-core/surface/places'
import {
  actionOf,
  ancestorsOf,
  treeOf,
  type SurfaceNode,
  type SurfaceTree,
} from 'attn-phone-core/surface/tree'
import { Effect, Option, Schema, Stream } from 'effect'
import {
  AppMessage,
  isOwnerMessage,
  type OwnerModel,
  type SurfaceMove,
  type SurfaceRun,
  type SurfaceWork,
} from './model'
import { Markdown, plainContext, pressLink } from './Markdown'
import { idsInText, mentionedIn, mentionsShown, wordsShown } from './mentions'
import { Owner, noSurfaceWork, surfaceKey } from './Owner'
import { copiesIdsIn, holdIdIn, textWithIds, type Touched } from './Reference'
import { Page, carries, diagramShown, pageScroll, paletteOf } from './Page'
import { Phone, type FileNews } from './Phone'
import { OnScreen } from './onScreen'
import { navigationOf } from './routes'
import { Alert, Field, QuietButton, dark, light, type H, type Palette } from './ui'

const SurfaceNamed = Schema.Struct({ pairingId: Schema.String, surfaceId: Schema.String })
type SurfaceNamed = typeof SurfaceNamed.Type

const homeOf = (owner: OwnerModel, pairingId: string): Home | undefined =>
  owner.homes.find((home) => home.pairing.id === pairingId)

type Text = Native.TextElement<AppMessage, never, Native.TextEvents>

/** Gives an element its words, and what a touch on an id in them does. */
type Says = (element: Text, text: string) => Text

const plainly: Says = (element, text) => element.children(text)

const Said = (h: H, palette: Palette, text: string, says = plainly) =>
  says(h.text.style({ fontSize: 14, lineHeight: 20, color: palette.muted }), text)

const Prose = Native.component({
  name: 'SurfaceProse',
  props: Schema.Struct({ ...SurfaceNamed.fields, text: Schema.String }),
  model: Schema.Null,
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      report: (_, { pairingId, text }) => ({
        markdowns: [text],
        diagrams: [],
        mentioned: mentionedIn(pairingId, idsInText(text)),
        ages: false,
      }),
    },
  },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
    return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
  },
  view: (h) => {
    const owner = h.reads.owner
    const { text, ...named } = h.props
    return Markdown(
      h,
      plainContext(
        paletteOf(owner),
        diagramShown(owner),
        mentionsShown(owner, named.pairingId),
        wordsShown(owner, named.pairingId),
        pressLink(named),
      ),
      text,
    )
  },
})

const MediaShown = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({ status: Schema.Literal('picture'), uri: Schema.String }),
  Schema.Struct({ status: Schema.Literal('file'), name: Schema.String }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])

const mediaNews = ({ pairingId, surfaceId, src }: typeof MediaNamed.Type) =>
  Subscription.make('media', [pairingId, surfaceId, src], () =>
    Stream.unwrap(
      Effect.map(Phone, (phone) =>
        phone.openFile(pairingId, { target: src, shownBy: shownBySurface(surfaceId) }),
      ),
    ).pipe(
      Stream.map((news: FileNews): AppMessage => {
        switch (news._tag) {
          case 'Receiving':
            return AppMessage.ReceivedFilePart({ file: news.file, received: news.received })
          case 'Saved':
            return AppMessage.SavedFile({ file: news.file })
          case 'Failed':
            return AppMessage.FailedFile({ message: news.message, refused: news.refused })
        }
      }),
    ),
  )

const MediaNamed = Schema.Struct({ ...SurfaceNamed.fields, src: Schema.String, alt: Schema.String })

const Media = Native.component({
  name: 'SurfaceMedia',
  props: MediaNamed,
  model: MediaShown,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => ({ status: 'loading' }) as const,
  update: ($, message) => {
    switch (message._tag) {
      case 'SavedFile':
        return $.set(
          message.file.kind === HomeGatewayFileKind.Picture
            ? { status: 'picture', uri: message.file.uri }
            : { status: 'file', name: message.file.name },
        )
      case 'FailedFile':
        return $.set({ status: 'failed', message: message.message })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : $.model
      }
    }
  },
  subscriptions: ({ props }) => [mediaNews(props)],
  view: (h, shown) => {
    const palette = paletteOf(h.reads.owner)
    const { alt, src, ...named } = h.props
    if (shown.status === 'loading') return Said(h, palette, 'Loading…')
    if (shown.status === 'failed') return Said(h, palette, alt || shown.message)
    const onPress = AppMessage.PressedFile({ ...named, target: src })
    return shown.status === 'picture'
      ? Pressable(h, { onPress })
          .prop('accessibilityRole', 'button')
          .prop('accessibilityLabel', alt || 'Picture')
          .children(
            Image(h, { source: { uri: shown.uri }, resizeMethod: 'resize' })
              .prop('testID', 'surface-picture')
              .style({ width: '100%', height: 200, resizeMode: 'contain' }),
          )
      : QuietButton(h, palette, `Play ${alt || shown.name}`, onPress)
  },
})

const Lift = Schema.Struct({
  id: Schema.String,
  /** Where the finger went down and where it is, once it moves. */
  finger: Schema.NullOr(
    Schema.Struct({ x0: Schema.Finite, y0: Schema.Finite, x: Schema.Finite, y: Schema.Finite }),
  ),
})
type Lift = typeof Lift.Type

/** What a node draws from besides itself. A node that none of it is about gets null, and is not drawn again. */
type Local = {
  readonly tree: SurfaceTree
  readonly work: SurfaceWork
  readonly touched: ReadonlySet<string>
  readonly lifted: string | null
  readonly drop: Drop | null
  readonly drawn: Readonly<Record<string, number>>
  /** Why the text of a field was not sent, by the field. */
  readonly refused: Readonly<Record<string, string>>
}

/** Whether the home can answer, or this is the copy that follows the finger while the person carries a node. */
type Standing = 'live' | 'away' | 'lifted'

type Look = {
  readonly standing: Standing
  readonly palette: Palette
  readonly named: SurfaceNamed
  readonly live: boolean
  readonly dark: boolean
  readonly touch: Touch
  readonly says: Says
  readonly touched: Touched<AppMessage>
}

/**
 * What a touch on a node does: it may select its words (`reads`), only copy an id in them (`copies`), copy one or
 * lift the node named (`lifts/<id>`), press what holds it (`presses`) or do nothing at all (`still`).
 */
type Touch = 'reads' | 'copies' | 'presses' | 'still' | `lifts/${string}`

const saying =
  (h: H, touch: Touch, touched: Touched<AppMessage>): Says =>
  (element, text) => {
    if (touch === 'still') return plainly(element, text)
    if (touch === 'presses') return copiesIdsIn(plainly(element, text), text, touched)
    return textWithIds(
      h,
      element,
      text,
      touched,
      touch.startsWith('lifts/')
        ? {
            onLongPress: AppMessage.LiftedInSurface({ id: touch.slice('lifts/'.length) }),
            onPressOut: AppMessage.LetGoInSurface(),
          }
        : null,
    )
  }

const NodeRef = Native.ref('SurfaceNode')
const InputRef = Native.ref('SurfaceInput')
const RootRef = Native.ref('Surface')

const gaps = { none: 0, small: 4, normal: 10, large: 18 }

const tones = (palette: Palette) => ({
  normal: palette.text,
  muted: palette.muted,
  accent: palette.accent,
  success: palette.working,
  warning: palette.waiting,
  error: palette.error,
})

const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

const shortDay = (value: string) => {
  const [, month, day] = /^\d{4}-(\d{2})-(\d{2})/.exec(value) ?? []
  const name = months[Number(month) - 1]
  return name === undefined ? value : `${name} ${Number(day)}`
}

const Words = (h: H, color: string, text: string, size = 15, says = plainly) =>
  says(h.text.style({ fontSize: size, lineHeight: Math.round(size * 1.4), color }), text)

const Heading = (h: H, palette: Palette, text: string, says = plainly) =>
  says(
    h.text
      .prop('accessibilityRole', 'header')
      .style({ fontSize: 15, lineHeight: 21, fontWeight: '600', color: palette.text }),
    text,
  )

const pill = (h: H, color: string, text: string, says = plainly) =>
  h.view
    .style({
      borderRadius: 999,
      borderWidth: 1,
      borderColor: color,
      paddingHorizontal: 8,
      paddingVertical: 1,
      alignSelf: 'flex-start',
    })
    .children(says(h.text.style({ fontSize: 12, lineHeight: 17, fontWeight: '600', color }), text))

const holdsId = (text: string, touched: Touched<AppMessage> | null) => {
  const onLongPress = touched === null ? undefined : holdIdIn(text, touched)
  return onLongPress === undefined ? {} : { onLongPress }
}

type ButtonLook = 'plain' | 'primary' | 'quiet' | 'danger'

const Button = (
  h: H,
  palette: Palette,
  label: string,
  look: ButtonLook,
  onPress: AppMessage,
  disabled: boolean,
  touched: Touched<AppMessage> | null = null,
) => {
  const fill = { plain: palette.sunken, primary: palette.accent, quiet: undefined, danger: palette.sunken }[
    look
  ]
  const ink = { plain: palette.text, primary: 'white', quiet: palette.accent, danger: palette.error }[look]
  const button = Pressable(h, {
    onPress,
    ...holdsId(label, touched),
    props: { disabled, pressedStyle: { opacity: 0.6 } },
  })
  return (touched === null ? button : copiesIdsIn(button, label, touched))
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      minHeight: 44,
      justifyContent: 'center',
      alignItems: 'center',
      alignSelf: 'flex-start',
      paddingHorizontal: look === 'quiet' ? 6 : 14,
      borderRadius: 10,
      opacity: disabled ? 0.45 : 1,
      ...(fill === undefined ? {} : { backgroundColor: fill }),
    })
    .children(h.text.style({ fontSize: 15, fontWeight: '600', color: ink }).children(label))
}

const OptionRow = (
  h: H,
  palette: Palette,
  option: string,
  picked: boolean,
  multiple: boolean,
  recommended: boolean,
  onPress: AppMessage,
  disabled: boolean,
  touched: Touched<AppMessage>,
) =>
  copiesIdsIn(
    Pressable(h, {
      onPress,
      ...holdsId(option, touched),
      props: { disabled, pressedStyle: { opacity: 0.7 } },
    }),
    option,
    touched,
  )
    .key(option)
    .prop('accessible', true)
    .prop('accessibilityRole', multiple ? 'checkbox' : 'radio')
    .prop('accessibilityLabel', recommended ? `${option}, recommended` : option)
    .prop('accessibilityState', { checked: picked, disabled })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      minHeight: 44,
      paddingVertical: 10,
      paddingHorizontal: 12,
      borderRadius: 10,
      borderWidth: 1,
      borderColor: picked ? palette.accent : palette.line,
    })
    .children(
      Mark(h, palette, picked, multiple),
      h.view.style({ flex: 1 }).children(Words(h, palette.text, option)),
      recommended ? pill(h, palette.accent, 'Recommended') : null,
    )

const Mark = (h: H, palette: Palette, on: boolean, square: boolean) =>
  h.view
    .style({
      width: 18,
      height: 18,
      borderRadius: square ? 5 : 9,
      borderWidth: on && !square ? 5 : 2,
      borderColor: on ? palette.accent : palette.muted,
      ...(on && square ? { backgroundColor: palette.accent } : {}),
      alignItems: 'center',
      justifyContent: 'center',
    })
    .children(
      on && square
        ? h.text.style({ fontSize: 11, lineHeight: 14, fontWeight: '700', color: 'white' }).children('✓')
        : null,
    )

type Props<K extends SurfaceKind> = SurfaceKinds[K]

type Drawing<K extends SurfaceKind> = (at: {
  readonly h: H
  readonly look: Look
  readonly node: SurfaceNode
  readonly props: Props<K>
  readonly work: SurfaceWork
  readonly run: SurfaceRun | undefined
  readonly held: boolean
  readonly refused: string | undefined
  readonly children: (place: Place) => ReadonlyArray<any>
  /** How many rows or children of the node to draw. */
  readonly upTo: number
  readonly child: (node: SurfaceNode, place: Place) => any
}) => any

type Place = 'row' | 'column'

// On an iPhone 17 Pro Simulator, the 1,000 rows of a table took 3.0 s to appear, and the 400 cards of a board in four
// lanes 1.7 s (s-4y6yrg). A row is about 40 points high, so 25 of them fill more than the screen.
const drawnAtFirst = 25
const drawsMore = 4

const ShowMore = (h: H, palette: Palette, id: string, total: number, upTo: number) =>
  total <= upTo
    ? null
    : QuietButton(h, palette, `Show more (${total - upTo} left)`, AppMessage.ShowedMoreInSurface({ id })).key(
        '/more',
      )

const columns = (h: H, { palette, says }: Look, head: ReadonlyArray<string>, rows: Props<'table'>['rows']) =>
  head.map((title, column) => {
    const cell = (text: string, index: number) =>
      says(
        h.text
          .key(String(index))
          .prop('numberOfLines', 1)
          .style({
            paddingHorizontal: 10,
            paddingVertical: 7,
            fontSize: index === 0 ? 13 : 14,
            lineHeight: 20,
            borderTopWidth: index === 0 ? 0 : 1,
            borderTopColor: palette.line,
            color: index === 0 ? palette.muted : palette.text,
            fontWeight: index === 0 ? '600' : '400',
          }),
        text,
      )
    return h.view
      .key(String(column))
      .style({ flexGrow: 1 })
      .children(cell(title, 0), ...rows.map((row, index) => cell(row[column] ?? '', index + 1)))
  })

const verdictTone = (palette: Palette, verdict: Verdict | undefined) =>
  verdict === 'kept' ? palette.working : palette.muted

const drawings: { readonly [K in SurfaceKind]: Drawing<K> } = {
  row: ({ h, props, children }) =>
    h.view
      .style({
        flexDirection: 'row',
        flexWrap: 'wrap',
        alignItems: 'flex-start',
        gap: gaps[props.gap ?? 'normal'],
      })
      .children(...children('row')),
  col: ({ h, look: { palette, says }, props, children }) =>
    h.view
      .style({
        gap: gaps[props.gap ?? 'normal'],
        ...(props.well
          ? { backgroundColor: palette.sunken, borderRadius: 10, padding: 10, minHeight: 64 }
          : {}),
      })
      .children(
        props.head === undefined ? null : Heading(h, palette, props.head, says).key('/head'),
        ...children('column'),
      ),
  card: ({ h, look: { palette, live, touched }, node, props, held, children }) => {
    const card = {
      gap: 6,
      padding: 12,
      borderRadius: 10,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
    }
    return props.actions?.press === undefined
      ? h.view.style(card).children(...children('column'))
      : Pressable(h, {
          onPress: AppMessage.PressedInSurface({ id: node.id }),
          ...(props.drag
            ? { onLongPress: AppMessage.LiftedInSurface({ id: node.id }) }
            : holdsId(labelsIn(node), touched)),
          onPressOut: AppMessage.LetGoInSurface(),
          props: { disabled: !live || held, pressedStyle: { backgroundColor: palette.sunken } },
        })
          .prop('accessibilityRole', 'button')
          .prop('accessibilityState', { disabled: !live || held })
          .style(card)
          .children(...children('column'))
  },
  text: ({ h, look: { palette, touch, says }, props }) =>
    says(
      h.text
        .prop('selectable', touch === 'reads')
        .style({ fontSize: 15, lineHeight: 21, color: tones(palette)[props.tone ?? 'normal'] }),
      props.text,
    ),
  md: ({ h, look: { named, standing }, node, props }) =>
    h.view.children(
      Prose(h, {
        key: `${standing === 'lifted' ? 'lifted' : 'prose'}/${node.id}`,
        props: { ...named, text: props.text },
      }),
    ),
  badge: ({ h, look: { palette, says }, props }) =>
    pill(h, tones(palette)[props.tone ?? 'accent'], props.text, says),
  date: ({ h, look: { palette }, props }) =>
    h.text
      .prop('numberOfLines', 1)
      .style({ fontSize: 13, lineHeight: 19, color: tones(palette)[props.tone ?? 'muted'] })
      .children(shortDay(props.value)),
  check: ({ h, look: { palette, live, touched }, node, props, work, held }) => {
    const checked = checkedIn(work.draft, node)
    const disabled = held || (!live && props.actions?.change !== undefined)
    const label = props.label ?? 'Check'
    return copiesIdsIn(
      Pressable(h, {
        onPress: AppMessage.CheckedInSurface({ id: node.id, checked: !checked }),
        ...holdsId(label, touched),
        props: { disabled, pressedStyle: { opacity: 0.6 } },
      }),
      label,
      touched,
    )
      .prop('accessible', true)
      .prop('accessibilityRole', 'checkbox')
      .prop('accessibilityLabel', label)
      .prop('accessibilityState', { checked, disabled })
      .style({ flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44 })
      .children(
        Mark(h, palette, checked, true),
        props.label === undefined
          ? null
          : h.view.style({ flexShrink: 1 }).children(Words(h, palette.text, props.label)),
      )
  },
  field: ({ h, look: { palette, live, says, touched }, node, props, work, held, refused }) => {
    const sends = props.actions?.submit !== undefined
    const lines = props.lines ?? 1
    const isTall = lines > 1
    const input = Field(h, palette, {
      label: props.label ?? props.placeholder ?? 'Text',
      placeholder: props.placeholder ?? '',
      value: typedIn(work.draft, node),
      disabled: held,
      invalid: refused !== undefined,
      lines,
      onInput: (text) => AppMessage.TypedInSurface({ id: node.id, text }),
    })
      .key('input')
      .ref(InputRef.at(node.id))
      .prop('returnKeyType', isTall ? 'default' : sends ? 'send' : 'done')
    return h.view
      .style({ gap: 4, alignSelf: 'stretch' })
      .children(
        props.label === undefined ? null : Heading(h, palette, props.label, says).key('label'),
        sends && live && !isTall
          ? input
              .prop('submitBehavior', 'submit')
              .on('submit', () => AppMessage.SubmittedInSurface({ id: node.id }))
          : input,
        refused === undefined ? null : Alert(h, palette, refused).key('/refused'),
        props.hint === undefined ? null : Said(h, palette, props.hint, says).key('hint'),
        sends && isTall
          ? Button(
              h,
              palette,
              held ? 'Sending…' : 'Send',
              'plain',
              AppMessage.SubmittedInSurface({ id: node.id }),
              !live || held,
              touched,
            ).key('send')
          : null,
      )
  },
  button: ({ h, look: { palette, live, touched }, node, props, held }) =>
    Button(
      h,
      palette,
      props.label,
      props.look ?? 'plain',
      AppMessage.PressedInSurface({ id: node.id }),
      !live || held || props.actions?.press === undefined,
      touched,
    ),
  form: ({ h, look: { palette, live, touched }, node, props, held, run, children }) =>
    h.view
      .style({ gap: gaps[props.gap ?? 'normal'] })
      .children(
        ...children('column'),
        props.submit === undefined
          ? null
          : Button(
              h,
              palette,
              held ? 'Sending…' : props.submit,
              'primary',
              AppMessage.SubmittedInSurface({ id: node.id }),
              !live || held,
              touched,
            ).key('/submit'),
        run?.status === 'sent' ? Said(h, palette, 'Sent.').key('/sent') : null,
      ),
  choice: ({ h, look: { palette, live, says, touched }, node, props, work, held }) => {
    const picked = pickedIn(work.draft, node)
    const disabled = held || (!live && props.actions?.change !== undefined)
    return h.view
      .prop('accessibilityRole', props.multiple ? 'none' : 'radiogroup')
      .style({ gap: 8, alignSelf: 'stretch' })
      .children(
        props.label === undefined ? null : Words(h, palette.text, props.label, 15, says).key('/label'),
        ...props.options.map((option) =>
          OptionRow(
            h,
            palette,
            option,
            picked.includes(option),
            props.multiple === true,
            option === props.recommended,
            AppMessage.PickedInSurface({ id: node.id, option }),
            disabled,
            touched,
          ),
        ),
      )
  },
  steps: ({ h, look: { palette, live, touched }, node, props, work, run, held, child }) => {
    const { index, verdicts } = stepIn(work.draft, node)
    const items = node.children
    const item = items[index]
    const step = (move: StepMove) => AppMessage.SteppedInSurface({ id: node.id, move })
    if (run?.status === 'sent')
      return h.view
        .style({ gap: 10 })
        .children(
          Said(h, palette, 'Sent.').key('sent'),
          QuietButton(h, palette, 'Answer again', step({ to: 'item', index: 0 })).key('again'),
        )
    const dots = h.view
      .key('dots')
      .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 6, flexShrink: 1 })
      .children(
        ...items.map((one, at) => {
          const verdict = verdicts[one.id]
          const color =
            at === index
              ? palette.accent
              : verdict === undefined
                ? palette.line
                : verdictTone(palette, verdict)
          return Pressable(h, { onPress: step({ to: 'item', index: at }), props: { hitSlop: 6 } })
            .key(one.id)
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', `Item ${at + 1}${verdict === undefined ? '' : `, ${verdict}`}`)
            .style({
              minWidth: 26,
              height: 26,
              borderRadius: 13,
              borderWidth: 1,
              borderColor: color,
              alignItems: 'center',
              justifyContent: 'center',
              ...(at === index ? { backgroundColor: palette.accent } : {}),
            })
            .children(
              h.text
                .style({
                  fontSize: 12,
                  fontWeight: '600',
                  color: at === index ? 'white' : verdict === undefined ? palette.muted : color,
                })
                .children(String(at + 1)),
            )
        }),
      )
    const back = Button(h, palette, 'Back', 'plain', step({ to: 'back' }), index === 0 || held).key('back')
    const bar = (...buttons: ReadonlyArray<any>) =>
      h.view
        .key('bar')
        .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 8 })
        .children(...buttons)
    const inOrder = { gap: 12, alignSelf: 'stretch' } as const
    if (item === undefined)
      return h.view.style(inOrder).children(
        h.view
          .key('where')
          .style({ flexDirection: 'row', justifyContent: 'space-between', gap: 12 })
          .children(dots, Words(h, palette.muted, 'Summary', 14).key('count')),
        h.view.key('summary').children(
          ...items.map((one, at) => {
            const verdict = verdicts[one.id]
            return Pressable(h, {
              onPress: step({ to: 'item', index: at }),
              ...holdsId(labelOf(one), touched),
              props: { pressedStyle: { opacity: 0.6 } },
            })
              .key(one.id)
              .prop('accessibilityRole', 'button')
              .style({
                flexDirection: 'row',
                alignItems: 'center',
                gap: 10,
                minHeight: 44,
                borderTopWidth: at === 0 ? 0 : 1,
                borderTopColor: palette.line,
              })
              .children(
                h.view
                  .style({ flex: 1 })
                  .children(
                    copiesIdsIn(Words(h, palette.text, `${at + 1}. ${labelOf(one)}`), labelOf(one), touched),
                  ),
                Words(
                  h,
                  verdictTone(palette, verdict),
                  verdict === undefined ? 'Not seen' : verdict === 'kept' ? 'Kept' : 'Skipped',
                  14,
                ),
              )
          }),
        ),
        bar(
          back,
          Button(
            h,
            palette,
            held ? 'Sending…' : (props.submit ?? 'Send answers'),
            'primary',
            AppMessage.SubmittedInSurface({ id: node.id }),
            !live || held,
            touched,
          ).key('send'),
        ),
      )
    return h.view.style(inOrder).children(
      h.view
        .key('where')
        .style({ flexDirection: 'row', justifyContent: 'space-between', gap: 12 })
        .children(dots, Words(h, palette.muted, `${index + 1} of ${items.length}`, 14).key('count')),
      h.view.key(`item/${item.id}`).children(child(item, 'column')),
      bar(
        back,
        Button(h, palette, 'Skip', 'plain', step({ to: 'next', verdict: 'skipped' }), held).key('skip'),
        Button(
          h,
          palette,
          index + 1 === items.length ? 'Review & send' : 'Keep & next',
          'primary',
          step({ to: 'next', verdict: 'kept' }),
          held,
        ).key('keep'),
      ),
    )
  },
  facts: ({ h, look: { palette, says, touch, touched }, props }) =>
    h.view.style({ gap: 6, alignSelf: 'stretch' }).children(
      ...props.rows.map(([label = '', value = ''], index) =>
        (touch === 'still' ? h.view : copiesIdsIn(h.view, `${label} ${value}`, touched))
          .key(String(index))
          .prop('accessible', true)
          .style({ flexDirection: 'row', gap: 12 })
          .children(
            h.view.style({ width: 110 }).children(Words(h, palette.muted, label, 14, says)),
            h.view.style({ flex: 1 }).children(Words(h, palette.text, value, 14, says)),
          ),
      ),
    ),
  items: ({ h, look: { palette, says, touch, touched }, props }) =>
    h.view
      .prop('accessibilityRole', 'list')
      .prop('accessibilityLabel', props.label)
      .style({ alignSelf: 'stretch', borderWidth: 1, borderColor: palette.line, borderRadius: 10 })
      .children(
        ...props.rows.map(([title = '', detail], index) =>
          (touch === 'still' ? h.view : copiesIdsIn(h.view, `${title} ${detail ?? ''}`, touched))
            .key(String(index))
            .prop('accessible', true)
            .style({
              gap: 2,
              paddingVertical: 8,
              paddingHorizontal: 12,
              borderTopWidth: index === 0 ? 0 : 1,
              borderTopColor: palette.line,
            })
            .children(
              Words(h, palette.text, title, 15, says).key('title'),
              detail === undefined ? null : Said(h, palette, detail, says).key('detail'),
            ),
        ),
      ),
  table: ({ h, look, node, props, upTo }) =>
    h.view.style({ gap: 6, alignSelf: 'stretch' }).children(
      props.caption === undefined ? null : Heading(h, look.palette, props.caption, look.says).key('caption'),
      h.scroll
        .key('table')
        .horizontal()
        .prop('nestedScrollEnabled', true)
        .prop('contentContainerStyle', { minWidth: '100%' })
        .style({ borderWidth: 1, borderColor: look.palette.line, borderRadius: 10, flexGrow: 0 })
        .children(...columns(h, look, props.head, props.rows.slice(0, upTo))),
      ShowMore(h, look.palette, node.id, props.rows.length, upTo),
    ),
  media: ({ h, look: { palette, named, standing, says }, node, props }) =>
    h.view.style({ gap: 6, alignSelf: 'stretch' }).children(
      Media(h, {
        key: `${standing === 'lifted' ? 'lifted' : 'media'}/${node.id}`,
        props: { ...named, src: props.src, alt: props.alt ?? '' },
      }),
      props.caption === undefined ? null : Said(h, palette, props.caption, says).key('caption'),
    ),
}

const answersPress = new Set(['card', 'button', 'check', 'field', 'choice'])

const pressesCard = (node: SurfaceNode) => node.kind === 'card' && actionOf(node, 'press') !== undefined

/** What a touch on the node itself does, where the node answers one. Android would select the text under a long press instead of lifting the card. */
const touchOf = (node: SurfaceNode, drags: boolean): Touch | null => {
  if (pressesCard(node)) return 'presses'
  if (drags) return `lifts/${node.id}`
  if (typeof node.props['file'] === 'string') return 'presses'
  return node.props['drag'] === true ? 'copies' : null
}

const ownLabels = (node: SurfaceNode): ReadonlyArray<unknown> => {
  const { text, head, rows, caption } = node.props
  if (node.kind === 'md') return []
  return [text, head, caption, rows].flat(2)
}

/** The labels that a press on the node presses, so not those of a control inside it. */
const labelsIn = (node: SurfaceNode): string =>
  [
    ...ownLabels(node).filter((label) => typeof label === 'string'),
    ...node.children
      .filter((one) => !answersPress.has(one.kind) && touchOf(one, one.props['drag'] === true) === null)
      .map(labelsIn),
  ].join('\n')

const placed = (place: Place, node: SurfaceNode) =>
  place === 'column'
    ? {}
    : node.kind === 'field' || (node.kind === 'col' && node.props['grow'] === true)
      ? { flexGrow: 1, flexBasis: 140, minWidth: 140 }
      : { flexShrink: 1, maxWidth: '100%' as const }

const drawNode = (
  h: H,
  node: SurfaceNode,
  local: Local | null,
  place: Place,
  around: Touch,
  standing: Standing,
  isDark: boolean,
  pairingId: string,
  surfaceId: string,
): any => {
  const live = standing !== 'away'
  const palette = isDark ? dark : light
  const work = local?.work ?? noSurfaceWork
  const run = work.runs[node.id]
  const held = run?.status === 'busy'
  const drags = node.props['drag'] === true && live && !held
  const touch = standing === 'lifted' ? 'still' : (touchOf(node, drags) ?? around)
  const touched: Touched<AppMessage> = (words) => AppMessage.TouchedWords({ pairingId, ...words })
  const look: Look = {
    palette,
    named: { pairingId, surfaceId },
    standing,
    live,
    dark: isDark,
    touch,
    says: saying(h, touch, touched),
    touched,
  }
  const child = (one: SurfaceNode, inPlace: Place) =>
    h.lazy(
      drawNode,
      one,
      local?.touched.has(one.id) ? local : null,
      inPlace,
      touch,
      standing,
      isDark,
      pairingId,
      surfaceId,
    )
  const drop = local?.drop?.target === node.id ? local.drop : null
  const line = () =>
    h.view
      .key('/drop')
      .style({ height: 3, borderRadius: 2, backgroundColor: palette.accent, alignSelf: 'stretch' })
  const upTo = local?.drawn[node.id] ?? drawnAtFirst
  const children = (inPlace: Place) => {
    const drawn = node.children.slice(0, upTo).map((one) => child(one, inPlace))
    const more = ShowMore(h, palette, node.id, node.children.length, upTo)
    if (drop === null) return [...drawn, more]
    const at = drop.before === null ? drawn.length : node.children.findIndex(({ id }) => id === drop.before)
    return [...drawn.slice(0, at), line(), ...drawn.slice(at), more]
  }
  const drawing = drawings[node.kind as SurfaceKind] as Drawing<any> | undefined
  const drawn =
    drawing === undefined
      ? Said(h, palette, 'Open this part on your computer.')
      : drawing({
          h,
          look,
          node,
          props: node.props,
          work,
          run,
          held,
          refused: local?.refused[node.id],
          children,
          child,
          upTo,
        })
  const target = typeof node.props['file'] === 'string' && !drags ? node.props['file'] : null
  const opens = target === null ? null : AppMessage.PressedFile({ pairingId, surfaceId, target })
  const presses = answersPress.has(node.kind) && (node.kind !== 'card' || pressesCard(node))
  const box =
    (drags || opens !== null) && !presses
      ? Pressable(h, {
          ...(opens === null ? {} : { onPress: opens }),
          ...(drags
            ? { onLongPress: AppMessage.LiftedInSurface({ id: node.id }) }
            : holdsId(labelsIn(node), touched)),
          onPressOut: AppMessage.LetGoInSurface(),
        }).prop('accessibilityRole', opens === null ? 'none' : 'button')
      : h.view
  return (standing === 'lifted' ? box : box.ref(NodeRef.at(node.id)))
    .key(node.id)
    .prop('testID', `surface/${node.id}`)
    .style({ gap: 4, opacity: local?.lifted === node.id ? 0.3 : held ? 0.6 : 1, ...placed(place, node) })
    .children(
      drawn.key('/drawn'),
      opens !== null && presses ? QuietButton(h, palette, 'Open file', opens).key('/file') : null,
      run?.status === 'failed' ? Alert(h, palette, run.reason).key('/reason') : null,
    )
}

const MeasureSurface = Command.make(
  'attn/MeasureSurface',
  { args: { ids: Schema.Array(Schema.String), by: Schema.Finite } },
  ({ ids, by }) =>
    Effect.gen(function* () {
      const host = yield* Native.Host
      const boxOf = yield* OnScreen
      const find = (ref: Renderer.Ref<NativeNode>) =>
        Renderer.Refs.use((refs) => refs.lookup(ref)).pipe(Effect.map(Option.getOrUndefined))
      const root = yield* find(RootRef)
      const page = root === undefined ? undefined : scrollAround(root)
      if (by !== 0 && page?.inner !== undefined) {
        const [view, content] = [boxOf(page), boxOf(page.inner)]
        if (view !== undefined && content !== undefined) {
          const end = Math.max(0, content.height - view.height)
          host.scrollTo(page, 0, Math.min(end, Math.max(0, view.y - content.y + by)), false)
        }
      }
      const nodes = new Map<string, Box>()
      for (const id of ids) {
        const node = yield* find(NodeRef.at(id))
        const box = node === undefined ? undefined : boxOf(node)
        if (box !== undefined) nodes.set(id, box)
      }
      const surface = (root === undefined ? undefined : boxOf(root)) ?? {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
      }
      const places: Places = { surface, nodes, page: (page && boxOf(page)) ?? null }
      return AppMessage.MeasuredSurface({ places })
    }),
)

const FocusInput = Command.make('attn/FocusInput', { args: { id: Schema.String } }, ({ id }) =>
  Effect.gen(function* () {
    const host = yield* Native.Host
    const input = yield* Renderer.Refs.use((refs) => refs.lookup(InputRef.at(id)))
    if (Option.isSome(input)) host.focus(input.value)
  }),
)

const scrollAround = (node: NativeNode): NativeNode | undefined => {
  let around = node.parent
  while (around !== undefined && around.inner === undefined) around = around.parent
  return around
}

const placedIds = (tree: SurfaceTree, lifted: string) => [
  ...new Set([
    lifted,
    ...[...tree.at.values()].flatMap(({ node }) =>
      node.props['drop'] === undefined ? [] : [node.id, ...node.children.map(({ id }) => id)],
    ),
  ]),
]

// 8 points each 16 ms carries a node past an iPhone's 874 points in under two seconds.
const edgeStep = 8

const Shown = Schema.declare((input): input is SurfaceTree => typeof input === 'object')
const Measured = Schema.declare((input): input is Places => typeof input === 'object')

const SurfaceModel = Schema.Struct({
  status: Schema.Literals(['loading', 'open', 'closed', 'off', 'too large']),
  title: Schema.String,
  tree: Schema.NullOr(Shown),
  lift: Schema.NullOr(Lift),
  places: Schema.NullOr(Measured),
  /** How many rows or children are drawn, by node, where the person asked for more than the first ones. */
  drawn: Schema.Record(Schema.String, Schema.Finite),
  /** Why the text of a field was not sent, by the field, until the person types in it. */
  refused: Schema.Record(Schema.String, Schema.String),
})
type SurfaceModel = typeof SurfaceModel.Type

const dropOf = ({ tree, lift, places }: SurfaceModel): Drop | null =>
  tree === null || places === null || lift === null || lift.finger === null
    ? null
    : dropAt(tree, places, lift.id, lift.finger.x, lift.finger.y)

const edgeOf = ({ lift, places }: SurfaceModel) =>
  places === null || lift === null || lift.finger === null ? 0 : edgeAt(places, lift.finger.y)

const lostIds = (work: SurfaceWork, tree: SurfaceTree) =>
  [...new Set([...draftedIds(work.draft), ...Object.keys(work.runs)])].filter((id) => !tree.at.has(id))

const localOf = (
  tree: SurfaceTree,
  work: SurfaceWork,
  { lift, drawn, refused }: SurfaceModel,
  drop: Drop | null,
): Local => {
  const about = [
    ...Object.keys({ ...drawn, ...refused }).filter((id) => tree.at.has(id)),
    ...draftedIds(work.draft),
    ...Object.keys(work.runs),
    ...(lift === null ? [] : [lift.id]),
    ...(drop === null ? [] : [drop.target]),
  ]
  const touched = new Set(about.flatMap((id) => [id, ...ancestorsOf(tree, id).map((node) => node.id)]))
  return { tree, work, touched, lifted: lift?.id ?? null, drop, drawn, refused }
}

const carried = (tree: SurfaceTree, work: SurfaceWork) =>
  Object.values(work.runs).reduce(
    (shown, run) =>
      run.status === 'busy' && run.move !== null
        ? moved(shown, run.move.target, run.move.dragged, run.move.before)
        : shown,
    tree,
  )

const words = (home: Home | undefined, model: SurfaceModel): string | null => {
  const elsewhere = 'This surface opens in attn on your computer.'
  if (model.status === 'closed') return 'This surface has closed.'
  if (model.status === 'too large')
    return 'This surface is too large for the phone. Open it on your computer.'
  if (home === undefined || model.status === 'off' || (home.api > 0 && home.api < homeSurfacesApi))
    return elsewhere
  if (model.tree !== null) return null
  return home.status !== 'online' && home.status !== 'connecting'
    ? `${home.pairing.homeName} is not connected. This comes back when it is.`
    : 'Loading'
}

const surfaceNews = ({ pairingId, surfaceId }: SurfaceNamed) =>
  Subscription.make('surface', [pairingId, surfaceId], () =>
    Stream.unwrap(Effect.map(Phone, (phone) => phone.watchSurface(pairingId, surfaceId))).pipe(
      Stream.map((change) => AppMessage.ChangedSurface({ change })),
    ),
  )

const atEdge = Subscription.make(
  'surface-edge',
  Stream.tick('16 millis').pipe(Stream.map(() => AppMessage.NearedPageEdge())),
)

/** A surface where an ask or a chat links it. It keeps its own tree, so that a change draws only the surface. */
export const Surface = Native.component({
  name: 'Surface',
  props: SurfaceNamed,
  model: SurfaceModel,
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      report: ({ lift }) => ({
        markdowns: [],
        diagrams: [],
        mentioned: [],
        ages: false,
        carrying: lift !== null,
      }),
    },
  },
}).make({
  init: () =>
    ({ status: 'loading', title: '', tree: null, lift: null, places: null, drawn: {}, refused: {} }) as const,
  update: ($, message) => {
    const { pairingId, surfaceId } = $.props
    const { tree, lift } = $.model
    const work = $.reads.owner.surfaces[surfaceKey(pairingId, surfaceId)] ?? noSurfaceWork
    const node = (id: string) => tree?.at.get(id)?.node
    const drafting = (id: string, change: Draft, answers = true) => {
      const within = tree === null || !answers ? undefined : answersAround(tree, id)
      return AppMessage.DraftedSurface({
        pairingId,
        surfaceId,
        change,
        answers: within === undefined ? null : { within: within.id, title: $.model.title },
      })
    }
    const draft = (id: string, change: Draft, answers = true) => $.send(Owner, drafting(id, change, answers))
    const act = (id: string, event: SurfaceEvent, move: SurfaceMove | null = null) => {
      const sends = tree === null ? null : sendOf(tree, work.draft, id, event)
      if (sends === null) return null
      return AppMessage.RanSurfaceAction({ pairingId, surfaceId, ...sends, move })
    }
    const run = (sent: AppMessage | null) =>
      sent !== null && isOwnerMessage(sent) ? $.send(Owner, sent) : $.model
    const submit = (id: string, event: SurfaceEvent) => {
      const refusal = tree === null ? null : refusalOf(tree, work.draft, id, event)
      if (refusal === null) return run(act(id, event))
      return $.evolve({ refused: refusal.reasons })
        .send(Owner, drafting(id, refusal.change, false))
        .run(FocusInput.make({ id: refusal.first }).pipe(Command.asNoop))
    }
    const measure = (id: string, by = 0) => MeasureSurface.make({ ids: placedIds(tree!, id), by })
    switch (message._tag) {
      case 'ChangedSurface': {
        const { change } = message
        if (change.status !== 'open') {
          const next = $.evolve({ status: change.status, tree: null, lift: null, places: null })
          return change.status === 'closed'
            ? next.send(Owner, AppMessage.LostSurfaceNodes({ pairingId, surfaceId, ids: null }))
            : next
        }
        const shown = treeOf(change.nodes, tree ?? undefined)
        const lost = lostIds(work, shown)
        const gone = lift !== null && !shown.at.has(lift.id)
        const next = $.evolve({
          status: 'open',
          title: change.title,
          tree: shown,
          ...(gone ? { lift: null, places: null } : {}),
        })
        const settled =
          lost.length === 0
            ? next
            : next.send(Owner, AppMessage.LostSurfaceNodes({ pairingId, surfaceId, ids: lost }))
        const held = tree === null ? null : holding(work.draft, tree, shown)
        return held === null || draftedIds(held).length === 0
          ? settled
          : settled.send(
              Owner,
              AppMessage.DraftedSurface({ pairingId, surfaceId, change: held, answers: null }),
            )
      }
      case 'TypedInSurface': {
        const { [message.id]: _, ...refused } = $.model.refused
        return $.evolve({ refused }).send(Owner, drafting(message.id, typing(message.id, message.text)))
      }
      case 'CheckedInSurface':
        return actionOf(node(message.id)!, 'change') === undefined
          ? draft(message.id, checking(message.id, message.checked))
          : run(act(message.id, { on: 'check', checked: message.checked }))
      case 'PickedInSurface': {
        if (work.runs[message.id]?.status === 'busy') return $.model
        const change = picking(work.draft, node(message.id)!, message.option)
        const sent = act(message.id, { on: 'pick', option: message.option })
        return sent !== null && isOwnerMessage(sent)
          ? draft(message.id, change).send(Owner, sent)
          : draft(message.id, change)
      }
      case 'SteppedInSurface':
        return draft(
          message.id,
          stepping(work.draft, node(message.id)!, message.move),
          message.move.to === 'next',
        )
      case 'PressedInSurface':
        return submit(message.id, { on: 'press' })
      case 'ShowedMoreInSurface':
        return $.evolve({
          drawn: {
            ...$.model.drawn,
            [message.id]: ($.model.drawn[message.id] ?? drawnAtFirst) * drawsMore,
          },
        })
      case 'SubmittedInSurface':
        return submit(message.id, { on: 'submit' })
      case 'LiftedInSurface':
        return node(message.id) === undefined
          ? $.model
          : $.evolve({ lift: { id: message.id, finger: null }, places: null }).run(measure(message.id))
      case 'LetGoInSurface':
        return lift === null || lift.finger !== null ? $.model : $.evolve({ lift: null })
      case 'StartedCarry': {
        const { x, y } = message
        return $.evolve({ lift: { id: message.id, finger: { x0: x, y0: y, x, y } } })
      }
      case 'MovedCarry':
        return lift === null || lift.finger === null
          ? $.model
          : $.evolve({ lift: { ...lift, finger: { ...lift.finger, x: message.x, y: message.y } } })
      case 'NearedPageEdge':
        return lift === null || tree === null ? $.model : $.run(measure(lift.id, edgeStep * edgeOf($.model)))
      case 'MeasuredSurface':
        return $.evolve({ places: message.places })
      case 'CancelledCarry':
        return $.evolve({ lift: null, places: null })
      case 'EndedCarry': {
        const drop = dropOf($.model)
        const letGo = $.evolve({ lift: null, places: null })
        if (lift === null || drop === null) return letGo
        const sent = act(
          drop.target,
          { on: 'drop', dragged: lift.id, before: drop.before },
          {
            dragged: lift.id,
            ...drop,
          },
        )
        return sent !== null && isOwnerMessage(sent) ? letGo.send(Owner, sent) : letGo
      }
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ model, props }) => [surfaceNews(props), edgeOf(model) !== 0 && atEdge],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, surfaceId } = h.props
    const home = homeOf(owner, pairingId)
    const said = words(home, model)
    const box = h.view.prop('testID', 'surface').ref(RootRef).style({
      gap: 10,
      padding: 14,
      borderRadius: 12,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
    })
    const title =
      model.title === ''
        ? null
        : textWithIds(
            h,
            h.text
              .key('/title')
              .prop('accessibilityRole', 'header')
              .style({ fontSize: 16, lineHeight: 22, fontWeight: '700', color: palette.text }),
            model.title,
            (words) => AppMessage.TouchedWords({ pairingId, ...words }),
          )
    const { tree, lift, places } = model
    if (said !== null || tree === null) return box.children(title, Said(h, palette, said ?? '').key('/said'))
    const work = owner.surfaces[surfaceKey(pairingId, surfaceId)] ?? noSurfaceWork
    const shown = carried(tree, work)
    const local = localOf(shown, work, model, dropOf(model))
    const rootsUpTo = model.drawn[''] ?? drawnAtFirst
    const standing = home?.status === 'online' ? 'live' : 'away'
    const draw = (node: SurfaceNode, about: Local | null): any =>
      h.lazy(drawNode, node, about, 'column', 'reads', standing, owner.dark, pairingId, surfaceId)
    const liftedBox = lift === null ? undefined : places?.nodes.get(lift.id)
    return Pan(h, {
      element: box,
      props: { threshold: 0, capture: true, cancelable: false },
      onStart: ({ x0, y0 }: Gesture) =>
        lift === null ? undefined : AppMessage.StartedCarry({ id: lift.id, x: x0, y: y0 }),
      onMove: ({ moveX, moveY }: Gesture) => AppMessage.MovedCarry({ x: moveX, y: moveY }),
      onEnd: AppMessage.EndedCarry(),
      onCancel: AppMessage.CancelledCarry(),
    }).children(
      title,
      ...shown.roots.slice(0, rootsUpTo).map((node) => draw(node, local.touched.has(node.id) ? local : null)),
      ShowMore(h, palette, '', shown.roots.length, rootsUpTo),
      lift !== null && places !== null && liftedBox !== undefined
        ? h.view
            .key('/lifted')
            .prop('testID', 'surface-lifted')
            .prop('pointerEvents', 'none')
            .style({
              position: 'absolute',
              left:
                liftedBox.x - places.surface.x + (lift.finger === null ? 0 : lift.finger.x - lift.finger.x0),
              top:
                liftedBox.y - places.surface.y + (lift.finger === null ? 0 : lift.finger.y - lift.finger.y0),
              width: liftedBox.width,
              shadowColor: '#000',
              shadowOpacity: 0.25,
              shadowRadius: 8,
              shadowOffset: { width: 0, height: 3 },
              elevation: 6,
            })
            .children(
              drawNode(
                h,
                tree.at.get(lift.id)!.node,
                null,
                'column',
                'still',
                'lifted',
                owner.dark,
                pairingId,
                surfaceId,
              ),
            )
        : null,
    )
  },
})

export const SurfaceScreen = Native.component({
  name: 'SurfacePage',
  props: SurfaceNamed,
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
    return Page(
      h,
      owner,
      { back: '‹ Back' },
      pageScroll(h)
        .prop('scrollEnabled', !carries(owner))
        .children(Surface(h, { key: h.props.surfaceId, props: h.props })),
    )
  },
})
