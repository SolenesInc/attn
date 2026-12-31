import { Image, Modal, Pressable, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Renderer from '@effect/ui/Renderer'
import type { ModelPick } from 'attn-phone-core/chat/chat'
import { Effect, Option, Schema } from 'effect'
import { chatIcons } from '../chatIcons.generated'
import { AgentModels, AppMessage, type OwnerModel } from '../model'
import { replyFailure } from '../Owner'
import { Phone, PhoneError } from '../Phone'
import { chatDark, type ChatPalette, type H } from '../ui'
import { Icon, Spinner, logoUriOf } from './Marks'
import { Retry } from './Rows'

export const ModelReads = Schema.Struct({
  asked: Schema.Finite,
  agents: Schema.Record(
    Schema.String,
    Schema.Struct({
      asked: Schema.Finite,
      reading: Schema.Boolean,
      models: Schema.NullOr(AgentModels),
      failed: Schema.NullOr(Schema.String),
    }),
  ),
})
export type ModelReads = typeof ModelReads.Type

export const noModelReads: ModelReads = { asked: 0, agents: {} }

export const ModelSheet = Schema.Struct({
  agent: Schema.String,
  model: Schema.NullOr(Schema.String),
  effort: Schema.String,
  unfolded: Schema.ReadonlySet(Schema.Finite),
  placed: Schema.Boolean,
})
export type ModelSheet = typeof ModelSheet.Type

/** What the chat runs on now, and what it goes on with from its next turn. */
export type ChatOn = {
  readonly running: string
  readonly agent: string
  readonly model: string
  readonly effort: string
}

type Group = AgentModels['groups'][number]
type Model = Group['models'][number]

const listed = (models: AgentModels | null | undefined, id: string) => {
  for (const group of models?.groups ?? []) {
    const model = group.models.find((candidate) => candidate.id === id)
    if (model !== undefined) return { group, model }
  }
  return undefined
}

const readOf = (reads: ModelReads, agent: string) =>
  Object.hasOwn(reads.agents, agent) ? reads.agents[agent] : undefined

/** The agents a home named in its last answer, which are the same whichever agent it was about. */
const agentsOf = (reads: ModelReads): AgentModels['agents'] =>
  Object.values(reads.agents)
    .filter(({ models }) => models !== null)
    .toSorted((a, b) => b.asked - a.asked)[0]?.models?.agents ?? []

const lacks = (reads: ModelReads, agent: string, again: boolean): boolean => {
  const read = readOf(reads, agent)
  return read === undefined || (read.models === null && !read.reading && (again || read.failed === null))
}

/** The agents whose models the screen shows and has not read, also those that failed when it may try again. */
export const unreadAgents = (
  reads: ModelReads,
  shown: ReadonlyArray<string>,
  again: boolean,
): ReadonlyArray<string> => [...new Set(shown)].filter((agent) => lacks(reads, agent, again))

export const startedRead = (reads: ModelReads, agent: string): ModelReads => {
  const asked = reads.asked + 1
  const models = readOf(reads, agent)?.models ?? null
  return { asked, agents: { ...reads.agents, [agent]: { asked, reading: true, models, failed: null } } }
}

export const endedRead = (
  reads: ModelReads,
  agent: string,
  asked: number,
  answer: { readonly models: AgentModels } | { readonly failed: string },
): ModelReads => {
  const read = readOf(reads, agent)
  if (read?.asked !== asked) return reads
  const ended = { failed: null, ...answer }
  return { ...reads, agents: { ...reads.agents, [agent]: { ...read, reading: false, ...ended } } }
}

export const openedSheet = (on: ChatOn): ModelSheet => ({
  agent: on.agent,
  model: on.model === '' ? null : on.model,
  effort: on.effort,
  unfolded: new Set(),
  placed: false,
})

export const turnedTo = (sheet: ModelSheet, on: ChatOn, agent: string): ModelSheet => ({
  ...openedSheet(on),
  ...(agent === on.agent ? {} : { agent, model: null }),
  placed: sheet.placed,
})

const keptEffort = ({ efforts, defaultEffort }: Model, effort: string): string =>
  efforts.includes(effort) ? effort : efforts.length === 0 ? '' : (defaultEffort ?? '')

export const markedModel = (sheet: ModelSheet, reads: ModelReads, id: string): ModelSheet => {
  const found = listed(readOf(reads, sheet.agent)?.models, id)
  return found ? { ...sheet, model: id, effort: keptEffort(found.model, sheet.effort) } : sheet
}

/** What the sheet's marks change about the chat, or undefined when they change nothing or cannot be used. */
export const pickIn = (sheet: ModelSheet, reads: ModelReads, on: ChatOn): ModelPick | undefined => {
  const models = readOf(reads, sheet.agent)?.models
  if (models?.status !== 'ready') return undefined
  const agent = sheet.agent === on.running ? {} : { agent: sheet.agent }
  if (models.groups.length === 0) return sheet.agent === on.agent ? undefined : { ...agent, model: '' }
  const found = sheet.model === null ? undefined : listed(models, sheet.model)
  if (found === undefined || found.group.unusable !== null) return undefined
  const same = sheet.agent === on.agent && found.model.id === on.model
  if (same && sheet.effort === on.effort) return undefined
  return {
    ...agent,
    model: same ? '' : found.model.id,
    ...(sheet.effort === '' ? {} : { effort: sheet.effort }),
  }
}

const withEffort = (name: string, effort: string) => (effort === '' ? name : `${name} · ${effort}`)

/** The words of the button in the message box. */
export const modelSaid = (reads: ModelReads, on: ChatOn, agentName: string): string => {
  const read = readOf(reads, on.agent)
  const name = agentsOf(reads).find(({ id }) => id === on.agent)?.name ?? agentName
  if (on.model === '' || read === undefined || (read.models === null && read.failed === null)) return name
  return withEffort(listed(read.models, on.model)?.model.name ?? on.model, on.effort)
}

export const modelLogo = (
  reads: ModelReads,
  on: ChatOn,
  logos: OwnerModel['logos'],
  runningLogo: string | null,
): string | null =>
  logoUriOf(
    logos,
    agentsOf(reads).find(({ id }) => id === on.agent)?.logo ?? (on.agent === on.running ? runningLogo : null),
  )

export class ReadModels extends Command.Service<ReadModels>()('attn/ReadModels', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    agent: Schema.String,
    read: Schema.Finite,
    renew: Schema.Boolean,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, agent, read, renew }) => {
        const failed = (message: string) => AppMessage.FailedReadModels({ agent, read, message })
        return phone
          .request(pairingId, {
            cmd: 'chat_models',
            session_id: sessionId,
            agent,
            ...(renew ? { renew } : {}),
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                if (reply.event !== 'chat_models_result') return failed(replyFailure(reply.event))
                if (reply.error !== undefined) return failed(reply.error)
                return AppMessage.SucceededReadModels({
                  agent,
                  read,
                  models: {
                    machine: reply.machine ?? '',
                    agents: (reply.agents ?? []).map(({ id, name, logo }) => ({
                      id,
                      name,
                      logo: logo ?? null,
                    })),
                    status: reply.status ?? 'unknown',
                    groups: (reply.groups ?? []).map((group) => ({
                      name: group.name ?? null,
                      detail: group.detail ?? null,
                      unusable: group.unusable ?? null,
                      models: group.models.map((model) => ({
                        id: model.id,
                        name: model.name,
                        efforts: model.efforts,
                        defaultEffort: model.default_effort ?? null,
                        price: model.price ?? null,
                        more: model.more === true,
                      })),
                    })),
                  },
                })
              },
              onFailure: ({ message }) => failed(message),
            }),
          )
      }
    }),
  )
}

export class PickModel extends Command.Service<PickModel>()('attn/PickModel', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    pick: Schema.Struct({
      agent: Schema.optionalKey(Schema.String),
      model: Schema.String,
      effort: Schema.optionalKey(Schema.String),
    }),
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, pick }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.pickModel(requestId, pick),
              catch: (error) =>
                new PhoneError({ message: error instanceof Error ? error.message : String(error) }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededPickModel(),
            onFailure: ({ message }) => AppMessage.FailedPickModel({ message }),
          }),
        )
    }),
  )
}

const Tabs = Native.ref('ModelTabs')
const beforeTab = 60

const ShowModelTab = Command.make('attn/ShowModelTab', { args: { x: Schema.Finite } }, ({ x }) =>
  Effect.flatMap(
    Renderer.Refs.use((refs) => refs.lookup(Tabs)),
    (tabs) =>
      Native.Host.useSync((host) => {
        if (Option.isSome(tabs)) host.scrollTo(tabs.value, Math.max(0, x - beforeTab), 0, false)
      }),
  ),
)
export const showModelTab = (x: number) => ShowModelTab.make({ x }).pipe(Command.asNoop)

const pressedStyle = { opacity: 0.6 }

const Down = (h: H, size: number, color: string) =>
  h.view.style({ transform: [{ rotate: '90deg' }] }).children(Icon(h, 'chevron', size, color))

const Logo = (h: H, uri: string | null, size: number, color: string) =>
  Image(h, { source: { uri: uri ?? chatIcons.agent.uri } }).style({
    width: size,
    height: size,
    tintColor: color,
    flexShrink: 0,
  })

export const ModelButton = (h: H, palette: ChatPalette, said: string, logoUri: string | null) =>
  Pressable(h, { onPress: AppMessage.PressedModels(), props: { pressedStyle } })
    .key('model')
    .prop('testID', 'chat-model')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', `Model, ${said}`)
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 6,
      minHeight: 44,
      paddingLeft: 2,
      paddingRight: 6,
      flexShrink: 1,
    })
    .children(
      Logo(h, logoUri, 16, palette.text),
      h.text
        .prop('numberOfLines', 1)
        .style({ flexShrink: 1, fontSize: 14, fontWeight: '500', color: palette.text })
        .children(said),
      Down(h, 14, palette.muted),
    )

const Told = (h: H, palette: ChatPalette, title: string, next: string | null) =>
  h.view
    .prop('testID', 'model-told')
    .style({ paddingHorizontal: 16, paddingVertical: 10 })
    .children(
      h.text.style({ fontSize: 15, lineHeight: 21, fontWeight: '600', color: palette.text }).children(title),
      next === null
        ? null
        : h.text.style({ fontSize: 15, lineHeight: 21, color: palette.muted }).children(next),
    )

const Tab = (
  h: H,
  palette: ChatPalette,
  agent: AgentModels['agents'][number],
  tab: {
    readonly on: boolean
    readonly dim: boolean
    readonly places: boolean
    readonly logo: string | null
  },
) => {
  const color = tab.on ? palette.page : tab.dim ? palette.muted : palette.text
  const view = Pressable(h, {
    onPress: AppMessage.PressedModelAgent({ agent: agent.id }),
    props: { pressedStyle, hitSlop: { top: 3, bottom: 3 } },
  })
    .key(agent.id)
    .prop('accessible', true)
    .prop('accessibilityRole', 'tab')
    .prop('accessibilityLabel', agent.name)
    .prop('accessibilityState', { selected: tab.on })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 6,
      height: 38,
      paddingHorizontal: 11,
      borderRadius: 19,
      borderWidth: 1,
      borderColor: tab.on ? palette.text : palette.line,
      backgroundColor: tab.on ? palette.text : palette.surface,
    })
    .children(
      Logo(h, tab.logo, 16, color),
      h.text.style({ fontSize: 14, fontWeight: '500', color }).children(agent.name),
    )
  return tab.places ? view.on('layout', ({ layout }) => AppMessage.PlacedModelAgent({ x: layout.x })) : view
}

const ModelRow = (
  h: H,
  palette: ChatPalette,
  { id, name, price }: Model,
  row: { readonly marked: boolean; readonly usable: boolean },
) =>
  Pressable(h, {
    onPress: AppMessage.PressedModel({ model: id }),
    props: { disabled: !row.usable, pressedStyle: { backgroundColor: palette.sunken } },
  })
    .key(id)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', price === null ? name : `${name}, ${price}`)
    .prop('accessibilityState', { selected: row.marked, disabled: !row.usable })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      minHeight: 44,
      paddingHorizontal: 16,
      ...(row.marked ? { backgroundColor: palette.sunken } : {}),
    })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .style({
          flex: 1,
          fontSize: 16,
          fontWeight: row.marked ? '600' : '400',
          color: row.usable ? palette.text : palette.muted,
        })
        .children(name),
      price === null ? null : h.text.style({ fontSize: 13, color: palette.muted }).children(price),
      row.marked ? Icon(h, 'check', 20, palette.accent) : null,
    )

const GroupRows = (h: H, palette: ChatPalette, group: Group, at: number, sheet: ModelSheet, on: ChatOn) => {
  const first = group.models.filter(({ more }) => !more)
  const held = (id: string) => id === sheet.model || (sheet.agent === on.agent && id === on.model)
  const folds =
    first.length < group.models.length &&
    !sheet.unfolded.has(at) &&
    !group.models.some(({ id, more }) => more && held(id))
  const beside = group.unusable ?? group.detail
  return h.view.key(String(at)).children(
    group.name === null
      ? null
      : h.view
          .key('payer')
          .style({
            flexDirection: 'row',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            paddingHorizontal: 16,
            paddingTop: 8,
          })
          .children(
            h.text.style({ fontSize: 13, fontWeight: '600', color: palette.muted }).children(group.name),
            beside === null
              ? null
              : h.text
                  .style({ flexShrink: 1, fontSize: 13, textAlign: 'right', color: palette.muted })
                  .children(beside),
          ),
    ...(folds ? first : group.models).map((model) =>
      ModelRow(h, palette, model, { marked: model.id === sheet.model, usable: group.unusable === null }),
    ),
    folds
      ? Pressable(h, { onPress: AppMessage.PressedMoreModels({ group: at }), props: { pressedStyle } })
          .key('more')
          .prop('accessible', true)
          .prop('accessibilityRole', 'button')
          .style({
            flexDirection: 'row',
            alignItems: 'center',
            gap: 10,
            minHeight: 44,
            paddingHorizontal: 16,
          })
          .children(
            h.text
              .style({ flex: 1, fontSize: 15, color: palette.muted })
              .children(`More models (${group.models.length - first.length})`),
            Down(h, 16, palette.muted),
          )
      : null,
  )
}

const Efforts = (h: H, palette: ChatPalette, efforts: ReadonlyArray<string>, marked: string) =>
  h.view
    .key('effort')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      paddingTop: 8,
      paddingRight: 12,
      paddingLeft: 16,
      borderTopWidth: 1,
      borderTopColor: palette.line,
    })
    .children(
      h.text.style({ fontSize: 13, color: palette.muted }).children('Effort'),
      h.view
        .style({
          flex: 1,
          flexDirection: 'row',
          padding: 2,
          borderRadius: 10,
          backgroundColor: palette.sunken,
        })
        .children(
          ...efforts.map((effort) =>
            Pressable(h, { onPress: AppMessage.PressedEffort({ effort }), props: { pressedStyle } })
              .key(effort)
              .prop('accessible', true)
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', `Effort, ${effort}`)
              .prop('accessibilityState', { selected: effort === marked })
              .style({
                flex: 1,
                height: 40,
                borderRadius: 8,
                alignItems: 'center',
                justifyContent: 'center',
                ...(effort === marked
                  ? { backgroundColor: palette === chatDark ? '#3a3a37' : palette.surface }
                  : {}),
              })
              .children(
                h.text
                  .prop('numberOfLines', 1)
                  .style({
                    fontSize: 13,
                    fontWeight: effort === marked ? '600' : '400',
                    color: palette.text,
                  })
                  .children(effort),
              ),
          ),
        ),
    )

const UseButton = (h: H, palette: ChatPalette, label: string, enabled: boolean) =>
  Pressable(h, {
    onPress: () => AppMessage.PressedUseModel({ requestId: crypto.randomUUID() }),
    props: { disabled: !enabled, pressedStyle: { opacity: 0.7 } },
  })
    .key('use')
    .prop('testID', 'model-use')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled: !enabled })
    .style({
      height: 46,
      marginTop: 8,
      marginHorizontal: 12,
      paddingHorizontal: 12,
      borderRadius: 12,
      alignItems: 'center',
      justifyContent: 'center',
      backgroundColor: palette.accent,
      opacity: enabled ? 1 : 0.4,
    })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .style({ fontSize: 16, fontWeight: '600', color: palette.onAccent })
        .children(label),
    )

const Tabbed = (
  h: H,
  palette: ChatPalette,
  sheet: ModelSheet,
  chat: {
    readonly on: ChatOn
    readonly agentName: string
    readonly working: boolean
    readonly reads: ModelReads
    readonly logos: OwnerModel['logos']
  },
) => {
  const { on, reads } = chat
  const agents = agentsOf(reads)
  const nameOf = (agent: string) =>
    agents.find(({ id }) => id === agent)?.name ?? (agent === on.running ? chat.agentName : agent)
  const read = readOf(reads, sheet.agent)
  const models = read?.models ?? null
  const name = nameOf(sheet.agent)
  const found = sheet.model === null ? undefined : listed(models, sheet.model)
  const pick = pickIn(sheet, reads, on)
  const said =
    models?.groups.length === 0
      ? name
      : sheet.model === null
        ? null
        : withEffort(found?.model.name ?? sheet.model, sheet.effort)
  const tells = models?.status === 'ready' && sheet.agent !== on.running
  return [
    agents.length === 0
      ? null
      : h.scroll
          .key('agents')
          .ref(Tabs)
          .prop('testID', 'model-agents')
          .prop('horizontal', true)
          .prop('showsHorizontalScrollIndicator', false)
          .prop('contentContainerStyle', { gap: 5, paddingHorizontal: 12, paddingBottom: 6 })
          .style({
            flexGrow: 0,
            flexShrink: 0,
            borderBottomWidth: 1,
            borderBottomColor: palette.line,
          })
          .children(
            ...agents.map((agent) => {
              const status = readOf(reads, agent.id)?.models?.status
              return Tab(h, palette, agent, {
                on: agent.id === sheet.agent,
                dim: status !== undefined && status !== 'ready',
                places: agent.id === sheet.agent && !sheet.placed,
                logo: logoUriOf(chat.logos, agent.logo),
              })
            }),
          ),
    h.scroll
      .key(`models/${sheet.agent}`)
      .prop('testID', 'model-list')
      .style({ flexGrow: 0, flexShrink: 1 })
      .children(
        ...(models === null
          ? [
              read === undefined || read.failed === null
                ? h.view
                    .key('reading')
                    .style({ minHeight: 44, alignItems: 'center', justifyContent: 'center' })
                    .children(Spinner(h, palette, 16))
                : h.view
                    .key('failed')
                    .style({
                      flexDirection: 'row',
                      alignItems: 'center',
                      gap: 12,
                      minHeight: 44,
                      paddingHorizontal: 16,
                      paddingVertical: 10,
                    })
                    .children(
                      h.text
                        .style({ flex: 1, fontSize: 15, lineHeight: 21, color: palette.muted })
                        .children(read.failed),
                      Retry(h, palette, AppMessage.PressedReadModels()),
                    ),
            ]
          : models.status !== 'ready'
            ? [
                Told(
                  h,
                  palette,
                  `${name} is not connected on ${models.machine}`,
                  models.status === 'signed_out' ? 'Sign in on your computer.' : null,
                ).key('blocked'),
              ]
            : models.groups.map((group, at) => GroupRows(h, palette, group, at, sheet, on))),
      ),
    ...(models?.status !== 'ready'
      ? []
      : [
          found === undefined || found.model.efforts.length === 0
            ? null
            : Efforts(h, palette, found.model.efforts, sheet.effort),
          tells
            ? h.text
                .key('tell')
                .prop('testID', 'model-tell')
                .style({
                  fontSize: 13,
                  lineHeight: 18,
                  color: palette.muted,
                  paddingHorizontal: 16,
                  paddingTop: 6,
                })
                .children(
                  `${chat.working ? `${nameOf(on.running)} finishes this reply first. ` : ''}${name} gets the messages and tool calls so far.`,
                )
            : null,
          UseButton(h, palette, said === null ? 'Choose a model' : `Use ${said}`, pick !== undefined),
        ]),
  ]
}

export const ModelSheetOver = (
  h: H,
  palette: ChatPalette,
  sheet: ModelSheet,
  chat: Parameters<typeof Tabbed>[3] & {
    /** The machine that the phone cannot reach, or null. */
    readonly gone: string | null
  },
) =>
  Modal(h, {
    onRequestClose: AppMessage.PressedCloseModels(),
    animationType: 'fade',
    transparent: true,
  }).children(
    h.view.style({ flex: 1 }).children(
      Pressable(h, { onPress: AppMessage.PressedCloseModels() })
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
        height: 60,
        backgroundColor: palette.surface,
      }),
      SafeArea(h)
        .key('safe')
        .prop('pointerEvents', 'box-none')
        .style({ flex: 1, justifyContent: 'flex-end' })
        .children(
          h.view
            .key('sheet')
            .prop('testID', 'model-sheet')
            .prop('accessibilityViewIsModal', true)
            .style({
              maxHeight: '86%',
              paddingBottom: 8,
              backgroundColor: palette.surface,
              borderTopLeftRadius: 20,
              borderTopRightRadius: 20,
            })
            .children(
              h.view
                .key('head')
                .style({
                  flexDirection: 'row',
                  alignItems: 'center',
                  height: 44,
                  paddingLeft: 16,
                  paddingRight: 2,
                })
                .children(
                  h.text
                    .prop('accessibilityRole', 'header')
                    .style({ flex: 1, fontSize: 17, fontWeight: '600', color: palette.text })
                    .children('Model'),
                  Pressable(h, { onPress: AppMessage.PressedCloseModels(), props: { pressedStyle } })
                    .prop('accessibilityRole', 'button')
                    .prop('accessibilityLabel', 'Close')
                    .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
                    .children(Icon(h, 'close', 20, palette.text)),
                ),
              ...(chat.gone === null
                ? Tabbed(h, palette, sheet, chat)
                : [
                    Told(
                      h,
                      palette,
                      `${chat.gone} is not connected`,
                      'You can choose a model when it is back.',
                    ).key('gone'),
                  ]),
            ),
        ),
    ),
  )
