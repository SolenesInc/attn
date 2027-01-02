import type { Stop } from 'attn-phone-core/agentQueue'
import { boardNameAt } from 'attn-phone-core/boards'
import * as Command from '@effect/ui/Command'
import * as Route from '@effect/ui/Route'
import * as Router from '@effect/ui/Router'
import { Effect, Schema } from 'effect'
import { AppMessage } from './model'

export const AppRoute = Route.union({
  Queue: Route.make('/'),
  Pairings: Route.make('/pairings'),
  Garden: Route.make('/garden'),
  Notebook: Route.make('/notebook'),
  NotebookFolder: Route.make('/notebook/:pairingId', {
    params: { pairingId: Schema.String },
    search: { folder: Schema.String },
  }),
  SessionFiles: Route.make('/session-files/:pairingId/:sessionId', {
    params: { pairingId: Schema.String, sessionId: Schema.String },
  }),
  BotDetails: Route.make('/bot/:pairingId/:bot', {
    params: { pairingId: Schema.String, bot: Schema.String },
    search: { tab: Schema.optional(Schema.String) },
  }),
  /** Opens `board`, or a new one called `name`. `press` names the press that opened it, which acts once. */
  Board: Route.make('/board/:pairingId', {
    params: { pairingId: Schema.String },
    search: {
      board: Schema.optional(Schema.String),
      name: Schema.optional(Schema.String),
      press: Schema.String,
    },
  }),
  Timing: Route.make('/timing'),
  Ask: Route.make('/ask/:pairingId/:askId', { params: { pairingId: Schema.String, askId: Schema.String } }),
  Seed: Route.make('/seed/:pairingId/:seedId', {
    params: { pairingId: Schema.String, seedId: Schema.String },
  }),
  Review: Route.make('/review/:pairingId', {
    params: { pairingId: Schema.String },
    search: { seedId: Schema.optional(Schema.String), note: Schema.optional(Schema.String) },
  }),
  Notifications: Route.make('/notifications/:pairingId', { params: { pairingId: Schema.String } }),
  Approvals: Route.make('/approvals/:pairingId', { params: { pairingId: Schema.String } }),
  Session: Route.make('/session/:pairingId/:sessionId', {
    params: { pairingId: Schema.String, sessionId: Schema.String },
    search: { call: Schema.optional(Schema.String), ask: Schema.optional(Schema.String) },
  }),
  AskCommand: Route.make('/ask-command/:pairingId/:askId/:index', {
    params: { pairingId: Schema.String, askId: Schema.String, index: Schema.String },
  }),
  File: Route.make('/file/:pairingId', {
    params: { pairingId: Schema.String },
    search: {
      target: Schema.String,
      askId: Schema.optional(Schema.String),
      sessionId: Schema.optional(Schema.String),
      entryId: Schema.optional(Schema.String),
      seedId: Schema.optional(Schema.String),
      surfaceId: Schema.optional(Schema.String),
      notebook: Schema.optional(Schema.String),
    },
  }),
  Surface: Route.make('/surface/:pairingId/:surfaceId', {
    params: { pairingId: Schema.String, surfaceId: Schema.String },
  }),
  Artifact: Route.make('/artifact/:pairingId/:artifactId', {
    params: { pairingId: Schema.String, artifactId: Schema.String },
    search: { askId: Schema.optional(Schema.String), state: Schema.optional(Schema.String) },
  }),
})
export type AppRoute = typeof AppRoute.Type

export type TabRoot = Extract<AppRoute, { readonly _tag: 'Queue' | 'Pairings' | 'Garden' | 'Notebook' }>

export const open = (route: AppRoute) => Router.push(AppRoute, route).pipe(Command.asNoop)

export const replacedBy = (route: AppRoute) => Router.replace(AppRoute, route).pipe(Command.asNoop)

export const askInChat = (pairingId: string, sessionId: string, ask: string) =>
  AppRoute.Session({ params: { pairingId, sessionId }, search: { ask } })

export const back = Router.Back.make().pipe(Command.asNoop)

export const openArtifact = ({
  pairingId,
  askId,
  artifactId,
  state,
}: {
  readonly pairingId: string
  readonly askId?: string
  readonly artifactId: string
  readonly state: string
}) =>
  open(
    AppRoute.Artifact({
      params: { pairingId, artifactId },
      search: {
        ...(askId === undefined ? {} : { askId }),
        ...(state === '' ? {} : { state }),
      },
    }),
  )

export class ShowRoot extends Command.Service<ShowRoot>()('attn/ShowRoot', {
  args: { root: AppRoute, top: Schema.NullOr(AppRoute) },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const router = yield* Router.Router
      let shown: AppRoute['_tag'] = 'Queue'
      return ({ root, top }) =>
        Effect.gen(function* () {
          const keepsRoot = top !== null && root._tag === shown && router.location().index > 0
          const stays = keepsRoot ? 1 : 0
          for (let index = router.location().index; index > stays; index--) yield* router.back
          if (keepsRoot) return yield* router.replace(top)
          yield* router.replace(root)
          shown = root._tag
          if (top !== null) yield* router.push(top)
        })
    }),
  )
}

export const showRoot = (root: TabRoot, top: AppRoute | null = null) =>
  ShowRoot.make({ root, top }).pipe(Command.asNoop)

export const stopRoute = ({ pairingId, sessionId, askId }: Stop) =>
  askId === null
    ? AppRoute.Session({ params: { pairingId, sessionId }, search: {} })
    : AppRoute.Ask({ params: { pairingId, askId } })

const openedBy = (message: AppMessage): AppRoute | undefined => {
  switch (message._tag) {
    case 'PressedAsk':
      return AppRoute.Ask({ params: { pairingId: message.pairingId, askId: message.askId } })
    case 'PressedRunCommand':
      return AppRoute.AskCommand({
        params: { pairingId: message.pairingId, askId: message.askId, index: String(message.index) },
      })
    case 'PressedSeed':
      return AppRoute.Seed({ params: { pairingId: message.pairingId, seedId: message.seedId } })
    case 'PressedReview': {
      const { pairingId, seedId, note } = message
      return AppRoute.Review({
        params: { pairingId },
        search: { ...(seedId === undefined ? {} : { seedId }), ...(note === undefined ? {} : { note }) },
      })
    }
    case 'PressedFile': {
      const { _tag, pairingId, ...search } = message
      return AppRoute.File({ params: { pairingId }, search })
    }
    case 'PressedSessionFiles': {
      const { pairingId, sessionId } = message
      return AppRoute.SessionFiles({ params: { pairingId, sessionId } })
    }
    case 'PressedBotDetails': {
      const { pairingId, bot, tab } = message
      return AppRoute.BotDetails({ params: { pairingId, bot }, search: tab === undefined ? {} : { tab } })
    }
    case 'PressedBoard':
      return AppRoute.Board({
        params: { pairingId: message.pairingId },
        search: { board: message.board, press: crypto.randomUUID() },
      })
    case 'PressedNewBoard':
      return AppRoute.Board({
        params: { pairingId: message.pairingId },
        search: { name: boardNameAt(new Date()), press: crypto.randomUUID() },
      })
    case 'PressedNotebookFolder':
      return AppRoute.NotebookFolder({
        params: { pairingId: message.pairingId },
        search: { folder: message.folder },
      })
    case 'PressedSurface':
      return AppRoute.Surface({ params: { pairingId: message.pairingId, surfaceId: message.surfaceId } })
    case 'PressedNotifications':
      return AppRoute.Notifications({ params: { pairingId: message.pairingId } })
    case 'PressedApprovals':
      return AppRoute.Approvals({ params: { pairingId: message.pairingId } })
    case 'PressedSession':
      return AppRoute.Session({
        params: { pairingId: message.pairingId, sessionId: message.sessionId },
        search: message.ask === undefined ? {} : { ask: message.ask },
      })
    default:
      return undefined
  }
}

export const navigationOf = (message: AppMessage) => {
  switch (message._tag) {
    case 'PressedQueueTab':
      return showRoot(AppRoute.Queue())
    case 'PressedGardenTab':
      return showRoot(AppRoute.Garden())
    case 'PressedNotebookTab':
      return showRoot(AppRoute.Notebook())
    case 'PressedPairingsTab':
      return showRoot(AppRoute.Pairings())
    case 'PressedBack':
      return back
    case 'PressedTrackStop':
      return replacedBy(stopRoute(message))
    default: {
      const route = openedBy(message)
      return route && open(route)
    }
  }
}

export const isList = ({ _tag }: AppRoute): boolean =>
  _tag === 'Queue' ||
  _tag === 'Garden' ||
  _tag === 'Notebook' ||
  _tag === 'NotebookFolder' ||
  _tag === 'Pairings'

export const ListPlace = Schema.Struct({ index: Schema.Int, beside: Schema.Array(AppRoute) })
export type ListPlace = typeof ListPlace.Type

export class ShowFrom extends Command.Service<ShowFrom>()('attn/ShowFrom', {
  args: { index: Schema.Int, routes: Schema.Array(AppRoute) },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Router.Router,
      (router) =>
        ({ index, routes }) =>
          Effect.gen(function* () {
            const [first, ...rest] = routes
            const stays = first === undefined ? index - 1 : index
            while (router.location().index > stays) yield* router.back
            if (first === undefined) return
            yield* router.location().index === index ? router.replace(first) : router.push(first)
            for (const route of rest) yield* router.push(route)
          }),
    ),
  )
}

const showFrom = (index: number, routes: ReadonlyArray<AppRoute>) =>
  ShowFrom.make({ index, routes }).pipe(Command.asNoop)

export const listNavigationOf = (message: AppMessage, { index, beside }: ListPlace) => {
  if (message._tag === 'PressedBack') return showFrom(index, beside)
  const route = openedBy(message)
  if (route === undefined) return navigationOf(message)
  return showFrom(index + 1, isList(route) ? [route, ...beside] : [route])
}

export const isSameScreen = (a: AppRoute, b: AppRoute): boolean =>
  a._tag === 'Session' && b._tag === 'Session'
    ? a.params.pairingId === b.params.pairingId && a.params.sessionId === b.params.sessionId
    : AppRoute.print(a) === AppRoute.print(b)

export const opensBeside = (message: AppMessage, place: ListPlace | undefined): boolean => {
  const shown = place?.beside[0]
  const route = openedBy(message)
  return shown !== undefined && route !== undefined && isSameScreen(route, shown)
}

export const mounted = Command.make('attn/Mounted', {}, () => Effect.succeed(AppMessage.Mounted())).make({})
