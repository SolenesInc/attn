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
  Timing: Route.make('/timing'),
  Ask: Route.make('/ask/:pairingId/:askId', { params: { pairingId: Schema.String, askId: Schema.String } }),
  Seed: Route.make('/seed/:pairingId/:seedId', {
    params: { pairingId: Schema.String, seedId: Schema.String },
  }),
  Notifications: Route.make('/notifications/:pairingId', { params: { pairingId: Schema.String } }),
  Approvals: Route.make('/approvals/:pairingId', { params: { pairingId: Schema.String } }),
  Session: Route.make('/session/:pairingId/:sessionId', {
    params: { pairingId: Schema.String, sessionId: Schema.String },
    search: { call: Schema.optional(Schema.String) },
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
  Artifact: Route.make('/artifact/:pairingId/:askId/:artifactId', {
    params: { pairingId: Schema.String, askId: Schema.String, artifactId: Schema.String },
    search: { state: Schema.optional(Schema.String) },
  }),
})
export type AppRoute = typeof AppRoute.Type

export type TabRoot = Extract<AppRoute, { readonly _tag: 'Queue' | 'Pairings' | 'Garden' | 'Notebook' }>

export const open = (route: AppRoute) => Router.push(AppRoute, route).pipe(Command.asNoop)

export const back = Router.Back.make().pipe(Command.asNoop)

export const openArtifact = ({
  state,
  ...params
}: {
  readonly pairingId: string
  readonly askId: string
  readonly artifactId: string
  readonly state: string
}) => open(AppRoute.Artifact({ params, search: state === '' ? {} : { state } }))

export class ShowRoot extends Command.Service<ShowRoot>()('attn/ShowRoot', {
  args: { root: AppRoute, top: Schema.NullOr(AppRoute) },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Router.Router,
      (router) =>
        ({ root, top }) =>
          Effect.gen(function* () {
            for (let index = router.location().index; index > 0; index--) yield* router.back
            yield* router.replace(root)
            if (top !== null) yield* router.push(top)
          }),
    ),
  )
}

export const showRoot = (root: TabRoot, top: AppRoute | null = null) =>
  ShowRoot.make({ root, top }).pipe(Command.asNoop)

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
    case 'PressedAsk':
      return open(AppRoute.Ask({ params: { pairingId: message.pairingId, askId: message.askId } }))
    case 'PressedRunCommand':
      return open(
        AppRoute.AskCommand({
          params: { pairingId: message.pairingId, askId: message.askId, index: String(message.index) },
        }),
      )
    case 'PressedSeed':
      return open(AppRoute.Seed({ params: { pairingId: message.pairingId, seedId: message.seedId } }))
    case 'PressedFile': {
      const { _tag, pairingId, ...search } = message
      return open(AppRoute.File({ params: { pairingId }, search }))
    }
    case 'PressedSessionFiles': {
      const { pairingId, sessionId } = message
      return open(AppRoute.SessionFiles({ params: { pairingId, sessionId } }))
    }
    case 'PressedNotebookFolder':
      return open(
        AppRoute.NotebookFolder({
          params: { pairingId: message.pairingId },
          search: { folder: message.folder },
        }),
      )
    case 'PressedSurface':
      return open(
        AppRoute.Surface({ params: { pairingId: message.pairingId, surfaceId: message.surfaceId } }),
      )
    case 'PressedNotifications':
      return open(AppRoute.Notifications({ params: { pairingId: message.pairingId } }))
    case 'PressedApprovals':
      return open(AppRoute.Approvals({ params: { pairingId: message.pairingId } }))
    case 'PressedSession':
      return open(
        AppRoute.Session({
          params: { pairingId: message.pairingId, sessionId: message.sessionId },
          search: {},
        }),
      )
    default:
      return undefined
  }
}

export const mounted = Command.make('attn/Mounted', {}, () => Effect.succeed(AppMessage.Mounted())).make({})
