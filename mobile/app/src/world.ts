import { Keyboard } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as NativeRouter from '@effect/ui-native/NativeRouter'
import { TestDevice } from '@effect/ui-native/testing'
import * as Component from '@effect/ui/Component'
import * as Renderer from '@effect/ui/Renderer'
import { Locator, Play, TestHost } from '@effect/ui/testing'
import { toBase64 } from 'attn-phone-core/bytes'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { AttachmentOwner, UploadedAttachment } from 'attn-phone-core/uploads'
import { ChatRefused, type ModelPick, type ChatAnswer, type ChatView } from 'attn-phone-core/chat/chat'
import type { ChatCallAct } from 'attn-phone-core/chat/rows.generated'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import type { SeedWait } from 'attn-phone-core/garden/wait'
import type {
  CheckElement,
  ConditionElement,
  HomeGatewayAsk,
  HomeGatewayAskCommandRunState as RunState,
  HomeGatewayAskQuestionKind as QuestionKind,
  HomeGatewayAskWhenOp as WhenOp,
  HomeGatewayChatDraft,
  HomeGatewayChatFailureKind,
  HomeGatewayChatStopTarget,
  HomeGatewayCrewMemberBetweenSessions,
  HomeGatewayPlan,
  HomeGatewayPushBellScope,
  HomeGatewayPushLevel,
  HomeGatewayPushPrefs,
  HomeGatewaySeed,
  HomeGatewaySeedDetail,
  HomeGatewaySeedDetailEvent,
  HomeGatewaySeedStatus,
  HomeGatewaySeedWait,
  HomeGatewayQueueOrder,
  HomeGatewaySession,
  HomeGatewaySessionKind,
  HomeGatewaySessionState,
  HomeGatewayWaitWakes,
} from 'attn-phone-core/homeGateway/generated'
import type {
  ArtifactChange,
  LinkEvent,
  OpenTerminal,
  Reply,
  SurfaceChange,
  TerminalRequest,
  TerminalSink,
} from 'attn-phone-core/link'
import type { FileLink } from 'attn-phone-core/files'
import type { HomeGatewayModuleChanged } from 'attn-phone-core/homeGateway/generated'
import {
  cardSurface,
  moduleCards,
  type CardShown,
  type Following,
  type ModuleData,
} from 'attn-phone-core/moduleCards'
import type { Box } from 'attn-phone-core/surface/places'
import type { ImageSource } from 'attn-phone-core/images'
import type { Pairing } from 'attn-phone-core/pairing'
import type { CrewMemberBetweenSessions, QueueSession } from 'attn-phone-core/queue'
import { Effect, Layer, Queue, Stream } from 'effect'
import { TestClock } from 'effect/testing'
import { AppNoDeps, appLayers } from './App'
import type { DraftCopy } from 'attn-phone-core/chat/draft'
import { composerKey } from './chatDrafts'
import type { AfterSettling, DiscardOutcome, KeptComment, KeptReview } from './model'
import { OnScreen } from './onScreen'
import { AppRoute } from './routes'
import { islandName } from './terminal/Island'
import { keepsModule, keptOnPhone, type Notice } from './keptOnPhone'
import { isRemembered, rememberedModules } from './rememberedModules'
import { tileCards, type CardAnswer } from './tileCards'
import { deliverWebViewMessage } from './webViewMessages'
import type { PickMode, PickedFile } from './native'
import {
  ImageRefusedError,
  Phone,
  PhoneError,
  type AttachmentSource,
  type BringNews,
  type Confirm,
  type FileNews,
  type HomeCommand,
  type PushEvent,
  type UploadNews,
} from './Phone'
import type { PushHome, PushTap, PushToken } from 'attn-phone-core/push'

export const personal: Pairing = {
  id: 'mac/p-personal',
  cloud: 'https://cloud.attn.codes',
  homeId: 'mac',
  homeNoisePub: 'key',
  homeName: 'Mac',
  profileId: 'p-personal',
  profileName: 'personal',
  pairedAt: Date.parse('2026-11-01T09:00:00Z'),
}
export const work: Pairing = { ...personal, id: 'mac/p-work', profileId: 'p-work', profileName: 'work' }
export const linux: Pairing = {
  ...personal,
  id: 'box/p-default',
  homeId: 'box',
  homeName: 'Box',
  profileId: 'p-default',
  profileName: 'default',
}

export const now = Date.parse('2026-11-02T12:00:00Z')
export const minutesAgo = (minutes: number) => now - minutes * 60_000

export const session = (
  id: string,
  title: string,
  state: QueueSession['state'],
  waitingSince: number | null = null,
): QueueSession => ({
  id,
  kind: null,
  title,
  agent: 'mock-agent',
  agentName: null,
  agentLogo: null,
  state,
  failure: null,
  pickFailure: null,
  waitingSince,
  host: null,
  offline: false,
  terminalId: null,
  crewMember: null,
  crewMemberName: null,
  crewMemberIcon: null,
  crewMemberIconPng: null,
  chief: false,
  delegationRole: null,
  launch: null,
  scrollToBottom: null,
  pushBell: null,
  turnOwed: false,
  needsYou: null,
  bot: null,
  description: null,
  lastLine: null,
  lastLineAt: null,
  unread: 0,
  running: 0,
  workerOf: null,
  startedBy: null,
  closedAbove: [],
})

export const seed = (id: string, title: string, fields: Partial<GardenSeed> = {}): GardenSeed => ({
  id,
  slug: title.toLowerCase().replaceAll(' ', '-'),
  title,
  status: 'planted',
  tender: null,
  claimed: false,
  ready: true,
  plotId: null,
  waitsFor: [],
  progress: null,
  checks: null,
  stateChangedAt: now - 60_000,
  reason: null,
  wait: null,
  ...fields,
})

const matches = (shown: string, label: string | RegExp) =>
  typeof label === 'string' ? shown === label : label.test(shown)

export const testId = (id: string | RegExp): Locator.Locator => ({
  description: `testID ${String(id)}`,
  all: (root) =>
    Locator.elements(root).filter((node) => {
      const named = node.props?.['testID']
      return typeof named === 'string' && matches(named, id)
    }),
})

export const role = (name: string, label?: string | RegExp): Locator.Locator => ({
  description: `role ${name}${label === undefined ? '' : ` ${String(label)}`}`,
  all: (root) =>
    Locator.elements(root).filter((node) => {
      if (node.props?.['accessibilityRole'] !== name) return false
      if (label === undefined) return true
      const named = node.props['accessibilityLabel']
      return typeof named === 'string' ? matches(named, label) : matches(Locator.textOf(node), label)
    }),
})

export const nth = (locator: Locator.Locator, index: number): Locator.Locator => ({
  description: `${locator.description} #${index}`,
  all: (root) => {
    const found = locator.all(root)
    const node = found.at(index)
    return node === undefined ? [] : [node]
  },
})

export const textbox = (label: string): Locator.Locator => ({
  description: `textbox ${JSON.stringify(label)}`,
  all: (root) =>
    Locator.elements(root).filter(
      (node) => node.tag === 'input' && node.props?.['accessibilityLabel'] === label,
    ),
})

const date = (at: number) => new Date(at)

const gatewayWait = (wait: SeedWait): HomeGatewaySeedWait => ({
  note: wait.note,
  deadline: date(wait.deadline),
  conditions: wait.conditions.map((condition) => ({ ...condition }) as ConditionElement),
  wakes: wait.wakes as HomeGatewayWaitWakes,
  ...(wait.tenderSession === null ? {} : { tender_session: wait.tenderSession }),
  ...(wait.resumeBlocked === null ? {} : { resume_blocked: wait.resumeBlocked }),
  ...(wait.atRisk === null
    ? {}
    : { check: { state: 'at_risk', reason: wait.atRisk } as NonNullable<HomeGatewaySeedWait['check']> }),
  ...(wait.ended === null
    ? {}
    : {
        ended: {
          at: date(wait.ended.at),
          cause: wait.ended.cause,
          ...(wait.ended.detail === null ? {} : { detail: wait.ended.detail }),
          ...(wait.ended.woke === null ? {} : { woke: wait.ended.woke }),
        } as NonNullable<HomeGatewaySeedWait['ended']>,
      }),
})

const gatewaySeed = (seed: GardenSeed): HomeGatewaySeed => ({
  id: seed.id,
  slug: seed.slug,
  title: seed.title,
  status: seed.status as HomeGatewaySeedStatus,
  claimed: seed.claimed,
  ready: seed.ready,
  waits_for: [...seed.waitsFor],
  state_changed_at: date(seed.stateChangedAt),
  ...(seed.tender === null ? {} : { tender: seed.tender }),
  ...(seed.plotId === null ? {} : { plot_id: seed.plotId }),
  ...(seed.progress === null ? {} : { progress: { ...seed.progress } }),
  ...(seed.checks === null ? {} : { checks: { ...seed.checks } }),
  ...(seed.reason === null ? {} : { reason: seed.reason }),
  ...(seed.wait === null ? {} : { wait: gatewayWait(seed.wait) }),
})

const gatewayDetail = (
  detail: SeedDetail,
  requestId: string,
  extra?: { readonly bodySha256?: string; readonly bodyDocSha256?: string },
): HomeGatewaySeedDetail => ({
  event: 'seed_detail' as HomeGatewaySeedDetailEvent,
  request_id: requestId,
  seed: gatewaySeed(detail.seed),
  body: detail.body,
  ...(detail.bodyTooLarge === null
    ? {}
    : { body_too_large_bytes: detail.bodyTooLarge.bytes, max_frame_bytes: detail.bodyTooLarge.limit }),
  ...(extra?.bodySha256 === undefined ? {} : { body_sha256: extra.bodySha256 }),
  ...(detail.bodyDocJson === null ? {} : { body_doc_json: detail.bodyDocJson }),
  ...(detail.bodyDocTooLarge === null
    ? {}
    : {
        body_doc_too_large_bytes: detail.bodyDocTooLarge.bytes,
        max_frame_bytes: detail.bodyDocTooLarge.limit,
      }),
  ...(extra?.bodyDocSha256 !== undefined
    ? { body_doc_sha256: extra.bodyDocSha256 }
    : detail.bodyDocSha256 === null
      ? {}
      : { body_doc_sha256: detail.bodyDocSha256 }),
  checks: detail.checks.map((check) => ({
    id: check.id,
    text: check.text,
    state: check.state as CheckElement['state'],
    ...(check.from === null ? {} : { from: check.from }),
  })),
  children: detail.children.map(gatewaySeed),
  log: detail.log.map((entry) => ({
    id: entry.id,
    kind: entry.kind,
    body: entry.body,
    author: entry.author,
    created_at: date(entry.createdAt),
  })),
  log_total: detail.logTotal,
})

const gatewayRole = (role: QueueSession['delegationRole']) =>
  role === null
    ? {}
    : {
        delegation_role: {
          name: role.name,
          ...(role.builtin === null ? {} : { builtin: role.builtin }),
          ...(role.icon === null ? {} : { icon: role.icon }),
        },
      }

const gatewaySession = (session: QueueSession): HomeGatewaySession => ({
  id: session.id,
  title: session.title,
  ...(session.kind === null ? {} : { kind: session.kind as HomeGatewaySessionKind }),
  agent: session.agent,
  ...(session.agentName === null ? {} : { agent_name: session.agentName }),
  ...(session.agentLogo === null ? {} : { agent_logo: session.agentLogo }),
  state: session.state as HomeGatewaySessionState,
  ...(session.failure === null ? {} : { failure: session.failure as HomeGatewayChatFailureKind }),
  ...(session.pickFailure === null
    ? {}
    : { pick_failure: session.pickFailure as HomeGatewayChatFailureKind }),
  offline: session.offline,
  ...(session.waitingSince === null ? {} : { waiting_since: date(session.waitingSince) }),
  ...(session.host === null ? {} : { host: session.host }),
  ...(session.terminalId === null ? {} : { terminal_id: session.terminalId }),
  ...(session.crewMember === null ? {} : { crew_member: session.crewMember }),
  ...(session.crewMemberName === null ? {} : { crew_member_name: session.crewMemberName }),
  ...(session.crewMemberIcon === null ? {} : { crew_member_icon: session.crewMemberIcon }),
  ...(session.crewMemberIconPng === null ? {} : { crew_member_icon_png: session.crewMemberIconPng }),
  ...(session.chief ? { chief: true } : {}),
  ...(session.bot === null ? {} : { bot: session.bot }),
  ...(session.description === null ? {} : { description: session.description }),
  ...(session.lastLine === null ? {} : { last_line: session.lastLine }),
  ...(session.lastLineAt === null ? {} : { last_line_at: date(session.lastLineAt) }),
  ...(session.unread === 0 ? {} : { unread: session.unread }),
  ...(session.running === 0 ? {} : { running: session.running }),
  ...(session.workerOf === null ? {} : { worker_of: session.workerOf }),
  ...gatewayRole(session.delegationRole),
  ...(session.startedBy === null ? {} : { dispatcher_session_id: session.startedBy }),
  ...(session.closedAbove.length === 0
    ? {}
    : {
        closed_dispatchers: session.closedAbove.map(({ id, title, delegationRole, startedBy }) => ({
          id,
          title,
          agent: 'mock-agent',
          ...gatewayRole(delegationRole),
          ...(startedBy === null ? {} : { dispatcher_session_id: startedBy }),
        })),
      }),
  ...(session.launch === null
    ? {}
    : {
        launch: {
          step: session.launch.step,
          ...(session.launch.error === null ? {} : { error: session.launch.error }),
        },
      }),
  ...(session.scrollToBottom === null ? {} : { scroll_to_bottom: session.scrollToBottom }),
  ...(session.pushBell === null
    ? {}
    : {
        push_bell: {
          level: session.pushBell.level as HomeGatewayPushLevel,
          scope: session.pushBell.scope as HomeGatewayPushBellScope,
          ...(session.pushBell.until === null ? {} : { until: date(session.pushBell.until) }),
        },
      }),
  ...(session.turnOwed ? { turn_owed: true } : {}),
  ...(session.needsYou === null
    ? {}
    : {
        needs_you: {
          since: date(session.needsYou.since),
          ...(session.needsYou.asks.length === 0 ? {} : { asks: [...session.needsYou.asks] }),
          ...(session.needsYou.settles ? { settles: true } : {}),
          ...(session.needsYou.priority ? { priority: true } : {}),
        },
      }),
})

const gatewayMember = (member: CrewMemberBetweenSessions): HomeGatewayCrewMemberBetweenSessions => ({
  crew_member: member.crewMember,
  crew_member_name: member.name,
  ...(member.icon === null ? {} : { crew_member_icon: member.icon }),
  ...(member.iconPng === null ? {} : { crew_member_icon_png: member.iconPng }),
  ...(member.chief ? { chief: true } : {}),
})

const gatewayAsk = (ask: PhoneAsk): HomeGatewayAsk => ({
  id: ask.id,
  session_id: ask.sessionId,
  subject: ask.subject,
  created_at: date(ask.createdAt),
  parts: ask.parts.map((part) => ({
    ...(part.markdown === null ? {} : { markdown: part.markdown }),
    ...(part.amendedAt === null ? {} : { amended_at: date(part.amendedAt) }),
    ...(part.question === null
      ? {}
      : {
          question: {
            key: part.question.key,
            kind: part.question.kind as QuestionKind,
            prompt: part.question.prompt,
            ...(part.question.context === null ? {} : { context: part.question.context }),
            choices: part.question.choices.map((choice) => ({
              label: choice.label,
              ...(choice.description === null ? {} : { description: choice.description }),
            })),
            ...(part.question.recommended === null ? {} : { recommended: part.question.recommended }),
            ...(part.question.default === null
              ? {}
              : {
                  default: {
                    choice: part.question.default.choice,
                    due_at: date(part.question.default.dueAt),
                  },
                }),
            ...(part.question.when.length === 0
              ? {}
              : {
                  when: part.question.when.map((cond) => ({
                    key: cond.key,
                    op: cond.op as WhenOp,
                    value: cond.value,
                  })),
                }),
            ...(part.question.number === null
              ? {}
              : {
                  number: {
                    ...(part.question.number.integer ? { integer: true } : {}),
                    ...(part.question.number.min === null ? {} : { min: part.question.number.min }),
                    ...(part.question.number.max === null ? {} : { max: part.question.number.max }),
                  },
                }),
          },
        }),
  })),
  ...(ask.seedId === undefined ? {} : { seed_id: ask.seedId }),
  ...(ask.seedSlug === null ? {} : { seed_slug: ask.seedSlug }),
  ...(ask.seedTitle === null ? {} : { seed_title: ask.seedTitle }),
  ...(ask.crewMember === null ? {} : { crew_member: ask.crewMember }),
  ...(ask.bot === null ? {} : { bot: ask.bot }),
  ...(ask.routine === undefined ? {} : { routine: ask.routine }),
  ...(ask.chief ? { chief: true } : {}),
  ...(ask.stranded ? { stranded: true } : {}),
  ...(ask.re === null
    ? {}
    : {
        re: {
          ask_id: ask.re.askId,
          ...(ask.re.subject === null ? {} : { subject: ask.re.subject }),
          ...(ask.re.answer === null ? {} : { answer: ask.re.answer }),
          ...(ask.re.answeredAt === null ? {} : { answered_at: date(ask.re.answeredAt) }),
          ...(ask.re.answeredBy === null ? {} : { answered_by: ask.re.answeredBy }),
        },
      }),
  ...(ask.reply === null
    ? {}
    : {
        reply: {
          answers: ask.reply.answers.map((answer) => ({
            key: answer.key,
            picked: [...answer.picked],
            other: answer.other,
            text: answer.text,
            condition: answer.condition,
            attachment_names: [...answer.files],
          })),
          note: ask.reply.note,
          attachment_names: [...ask.reply.files],
          ...(ask.reply.dismissed ? { dismissed: true } : {}),
          answered_at: date(ask.reply.answeredAt),
        },
      }),
  ...(ask.tooLarge === null
    ? {}
    : { too_large_bytes: ask.tooLarge.bytes, max_frame_bytes: ask.tooLarge.limit }),
  files: ask.files.map(({ text, machine, path }) => ({ text, machine, path })),
  commands: ask.commands.map((command) => ({ ...command })),
  ...(ask.runsAt === null ? {} : { runs_at: { ...ask.runsAt } }),
  ...(ask.commandBlocks === null
    ? {}
    : {
        command_blocks: ask.commandBlocks.map((block) => ({
          index: block.index,
          machine: block.machine,
          path: block.path,
          ...(block.shell === null ? {} : { shell: block.shell }),
          ...(block.tail ? { tail: true } : {}),
          ...(block.file === null ? {} : { file: block.file }),
          runs: block.runs.map((run) => ({
            run: run.run,
            machine: run.machine,
            state: run.state as RunState,
            ...(run.exitCode === null ? {} : { exit_code: run.exitCode }),
            ...(run.durationMs === null ? {} : { duration_ms: run.durationMs }),
            ...(run.why === null ? {} : { why: run.why }),
          })),
        })),
      }),
})

type Pending<A> = {
  readonly succeed: (value: A) => void
  readonly fail: (error: PhoneError | ImageRefusedError | ChatRefused) => void
}

type ChatAsked = 'answer' | 'stop' | 'act' | 'continue' | 'dismissFailure' | 'pickModel'

export type Call =
  | ({
      readonly kind: 'request'
      readonly pairingId: string
      readonly command: HomeCommand
      readonly requestId?: string
    } & Pending<Reply>)
  | ({ readonly kind: 'loadPairings' } & Pending<ReadonlyArray<Pairing>>)
  | ({ readonly kind: 'scan' } & Pending<string | null>)
  | ({ readonly kind: 'pair'; readonly code: string } & Pending<Pairing>)
  | ({ readonly kind: 'registerPush'; readonly home: PushHome; readonly token: PushToken } & Pending<void>)
  | ({
      readonly kind: 'fetchImage'
      readonly pairingId: string
      readonly source: ImageSource
    } & Pending<string>)
  | ({ readonly kind: 'copy'; readonly text: string } & Pending<void>)
  | ({ readonly kind: 'confirm'; readonly question: Confirm } & Pending<boolean>)
  | ({ readonly kind: 'readFile'; readonly path: string; readonly atMost: number } & Pending<string>)
  | ({
      readonly kind: 'readFileBytes'
      readonly path: string
      readonly atMost: number
    } & Pending<Uint8Array>)
  | ({
      readonly kind: 'showFile'
      readonly how: 'play' | 'open'
      readonly path: string
      readonly mediaType: string
    } & Pending<boolean>)
  | ({ readonly kind: 'shareFile'; readonly path: string; readonly mediaType: string } & Pending<void>)
  | ({
      readonly kind: 'chat'
      readonly sessionId: string
      readonly asked: ChatAsked
      readonly answered?: { readonly call: string } & ChatAnswer
      readonly stopped?: { readonly target: HomeGatewayChatStopTarget; readonly requestId: string }
      readonly acted?: { readonly call: string; readonly act: ChatCallAct; readonly requestId: string }
      readonly dismissed?: { readonly requestId: string; readonly target?: 'run' | 'pick' }
      readonly picked?: ModelPick & { readonly requestId: string }
    } & Pending<void>)
  | ({ readonly kind: 'timing'; readonly reps: number } & Pending<string>)
  | ({
      readonly kind: 'pickAttachments'
      readonly source: AttachmentSource
      readonly mode: PickMode
    } & Pending<ReadonlyArray<PickedFile>>)

type SettleEffect = typeof TestHost.settle

export type ActiveUpload = {
  readonly pairingId: string
  readonly owner: AttachmentOwner
  readonly attachmentId: string
  readonly name: string
  readonly size: number
  readonly isImage: boolean
  readonly localPath: string
  readonly progress: (sent: number, total?: number) => SettleEffect
  readonly finish: (result?: Partial<UploadedAttachment>) => SettleEffect
  readonly fail: (message: string, refused?: boolean) => SettleEffect
  aborted: boolean
  done: boolean
}

export type ActiveBring = {
  readonly pairingId: string
  readonly sessionId: string
  readonly attachmentId: string
  readonly finish: (path: string) => SettleEffect
  readonly fail: (message: string, refused?: boolean) => SettleEffect
  aborted: boolean
  done: boolean
}

export type Terminal = {
  readonly pairingId: string
  readonly terminalId: string
  readonly request: TerminalRequest
  readonly sink: TerminalSink
  readonly input: Array<string>
  closed: boolean
}

export type FollowedChat = {
  readonly pairingId: string
  readonly sessionId: string
  readonly told: Array<string>
  readonly show: (view: ChatView) => void
  open: boolean
}

/** One transfer of a file that a screen asked for. It stays open until the screen has the file or closes. */
export type OpenedLink = {
  readonly pairingId: string
  readonly link: FileLink
  readonly tell: (news: FileNews) => void
  open: boolean
}

type Options = {
  readonly pairings?: ReadonlyArray<Pairing>
  readonly unreadablePairings?: string
  readonly pairingsLoad?: 'answered' | 'pending'
  readonly platform?: 'android' | 'ios'
  readonly drafts?: ReadonlyArray<DraftCopy>
  readonly comments?: ReadonlyArray<KeptComment>
  /** The reviews that an earlier run of the app kept, by the plan. */
  readonly reviews?: ReadonlyArray<readonly [string, KeptReview]>
  readonly cachedLogos?: Readonly<Record<string, string>>
  /** What an earlier run of the app kept of modules' screens, by its path. */
  readonly kept?: ReadonlyArray<readonly [string, string]>
  /** The files that an earlier run of the app saved, by their path. */
  readonly saved?: ReadonlyArray<readonly [string, Uint8Array]>
  readonly storageFails?: boolean
  /** Where an earlier run of the app was told to go after settling. */
  readonly afterSettling?: AfterSettling
}

const sendingFailure = (message: string) => new PhoneError({ message })

const makeWorld = (options: Options) =>
  Effect.gen(function* () {
    let stored: ReadonlyArray<Pairing> = options.pairings ?? []
    const saves: Array<ReadonlyArray<Pairing>> = []
    let saveFailure: string | null = null
    let afterSettling = options.afterSettling ?? 'next'
    const comments = new Map((options.comments ?? []).map((comment) => [comment.id, comment]))
    const reviews = new Map(options.reviews ?? [])
    const drafts = new Map((options.drafts ?? []).map((copy) => [composerKey(copy), copy]))
    const cachedLogos = new Map(Object.entries(options.cachedLogos ?? {}))
    const calls: Array<Call> = []
    const sent: Array<{ readonly pairingId: string; readonly command: HomeCommand }> = []
    const reconciled: Array<{
      readonly homeId: string
      readonly profileId: string
      readonly activeIds: ReadonlyArray<string>
    }> = []
    const terminals: Array<Terminal> = []
    const posted: Array<{ readonly node: unknown; readonly message: unknown }> = []
    const injected: Array<string> = []
    const artifactWatches: Array<string> = []
    const surfaceWatches: Array<string> = []
    const chats: Array<FollowedChat> = []
    const openedLinks: Array<OpenedLink> = []
    const uploads: Array<ActiveUpload> = []
    const brings: Array<ActiveBring> = []
    const discarded: Array<{ readonly pairingId: string; readonly attachmentId: string }> = []
    const discardOutcomes = new Map<string, Array<DiscardOutcome>>()
    const removedUploads: Array<string> = []
    const uploadDataUrls = new Map<string, string>()
    const uploadReadFailures = new Map<string, string>()
    const filesKeptFor: Array<ReadonlyArray<string>> = []
    const endScrolls = { count: 0 }
    const focused: Array<string> = []
    const artifactChanges = new Map<string, Queue.Queue<ArtifactChange>>()
    const artifactChangesOf = (pairingId: string, artifactId: string) =>
      Effect.suspend(() => {
        const key = `${pairingId}/${artifactId}`
        const known = artifactChanges.get(key)
        if (known) return Effect.succeed(known)
        return Effect.tap(Queue.unbounded<ArtifactChange>(), (created) =>
          Effect.sync(() => artifactChanges.set(key, created)),
        )
      })
    const surfaceChanges = new Map<string, Set<(change: SurfaceChange) => void>>()
    const boxes = new Map<string, Box>()
    type CardHub = ReturnType<typeof moduleCards>
    const cardHubs = new Map<string, CardHub>()
    const savedFiles = new Map(options.saved)
    const files = {
      held: (path: string) => savedFiles.get(path)?.length ?? -1,
      append: (path: string, bytes: Uint8Array) =>
        void savedFiles.set(path, new Uint8Array([...(savedFiles.get(path) ?? []), ...bytes])),
      rename: (path: string, to: string) => {
        savedFiles.set(to, savedFiles.get(path)!)
        savedFiles.delete(path)
      },
      remove: (path: string) => void savedFiles.delete(path),
      openedAt: () => {},
      read: async (path: string) => savedFiles.get(path)!,
    }
    const cardsOf = (pairingId: string) => {
      const hub =
        cardHubs.get(pairingId) ??
        moduleCards(
          (command) => void sent.push({ pairingId, command: command as HomeCommand }),
          rememberedModules(() => files, pairingId, keepsModule),
        )
      cardHubs.set(pairingId, hub)
      return hub
    }
    const hubUsers = new Set<{
      readonly pairingId: string
      readonly on: (hub: CardHub) => () => void
      stop: () => void
    }>()
    /** Uses the cards of a home's link, and those of the next link once that one ends. */
    const usingCards = (pairingId: string, on: (hub: CardHub) => () => void) => {
      const user = { pairingId, on, stop: on(cardsOf(pairingId)) }
      hubUsers.add(user)
      return () => {
        hubUsers.delete(user)
        user.stop()
      }
    }
    const endCards = (pairingId: string) => {
      cardHubs.get(pairingId)?.clear()
      cardHubs.delete(pairingId)
      for (const user of hubUsers) if (user.pairingId === pairingId) user.stop = user.on(cardsOf(pairingId))
    }
    const fed: Array<{ readonly instance: string; readonly fed: Record<string, unknown> }> = []
    const cardAnswers: Array<CardAnswer> = []
    const cardActions: Array<string> = []
    const cardViews = new Set<string>()
    const disk = new Map<string, string>(options.kept)
    const notices: Array<Notice & { readonly read: () => void }> = []
    const onPhone = keptOnPhone({
      keep: (path, stored) => void (stored === null ? disk.delete(path) : disk.set(path, stored)),
      stored: () => [...disk.values()],
      request: (pairingId, command) => {
        sent.push({ pairingId, command: command as HomeCommand })
        return Effect.runPromise(
          pending((answer) => ({
            kind: 'request',
            pairingId,
            command: command as HomeCommand,
            ...answer,
          })),
        )
      },
      follow: (pairingId, module, changed) => {
        let following: Following | null = null
        let wanted: ReadonlyArray<ReadonlyArray<string>> = []
        const close = usingCards(pairingId, (hub) => {
          following = hub.follow(module, changed)
          following.want(wanted)
          return following.close
        })
        return {
          want: (wants) => {
            wanted = wants
            following?.want(wants)
          },
          close,
        }
      },
      show: (pairingId, fed) => cards.show(pairingId, fed),
      tell: (notice) => new Promise((read) => void notices.push({ ...notice, read })),
    })
    const fork = Effect.runForkWith(yield* Effect.context<never>())
    const cards = tileCards(
      () => ({
        feed: (instance, text) => {
          cardViews.add(instance)
          fed.push({ instance, fed: JSON.parse(text) as Record<string, unknown> })
        },
        answer: (_, text) => void cardAnswers.push(JSON.parse(text) as CardAnswer),
        act: (_, action) => void cardActions.push(action),
        forget: (instance) => void cardViews.delete(instance),
        timing: () => Promise.reject(new Error('no timing')),
        moduleTiming: () => Promise.resolve(null),
      }),
      onPhone.of,
      onPhone.save,
      (run, ms) => {
        const waiting = fork(Effect.andThen(Effect.sleep(ms), Effect.sync(run)))
        return () => waiting.interruptUnsafe()
      },
    )
    const links = new Map<string, Queue.Queue<LinkEvent>>()
    const linkLog: Array<string> = []
    const linkOf = (pairingId: string) =>
      Effect.suspend(() => {
        const known = links.get(pairingId)
        if (known) return Effect.succeed(known)
        return Effect.tap(Queue.unbounded<LinkEvent>(), (created) =>
          Effect.sync(() => links.set(pairingId, created)),
        )
      })
    const pushEvents = yield* Queue.unbounded<PushEvent>()
    const taps = yield* Queue.unbounded<PushTap>()

    const pending = <A, E extends PhoneError | ImageRefusedError = PhoneError>(
      call: (answer: Pending<A>) => Call,
    ): Effect.Effect<A, E> =>
      Effect.callback<A, E>((resume) => {
        const entry = call({
          succeed: (value) => resume(Effect.succeed(value)),
          fail: (error) => resume(Effect.fail(error as E)),
        })
        calls.push(entry)
        return Effect.sync(() => {
          const index = calls.indexOf(entry)
          if (index >= 0) calls.splice(index, 1)
        })
      })

    const phone = Phone.of({
      loadPairings:
        options.unreadablePairings !== undefined
          ? Effect.fail(new PhoneError({ message: options.unreadablePairings }))
          : options.pairingsLoad === 'pending'
            ? pending((answer) => ({ kind: 'loadPairings', ...answer }))
            : Effect.sync(() => {
                onPhone.start(stored)
                return stored
              }),
      remembers: (pairingId, module) => Effect.sync(() => isRemembered(files, pairingId, module)),
      savePairings: (pairings) =>
        Effect.suspend(() => {
          saves.push(pairings)
          if (saveFailure !== null) return Effect.fail(new PhoneError({ message: saveFailure }))
          stored = pairings
          return Effect.void
        }),
      keptAfterSettling: Effect.sync(() => afterSettling),
      keepAfterSettling: (choice) =>
        Effect.sync(() => {
          afterSettling = choice
        }),
      scan: pending((answer) => ({ kind: 'scan', ...answer })),
      pair: (code) => pending((answer) => ({ kind: 'pair', code, ...answer })),
      link: (target) =>
        Stream.unwrap(
          Effect.map(linkOf(target.id), (link) => {
            linkLog.push(`open ${target.id}`)
            return Stream.fromQueue(link).pipe(
              Stream.ensuring(
                Effect.sync(() => {
                  linkLog.push(`close ${target.id}`)
                  endCards(target.id)
                }),
              ),
            )
          }),
        ),
      request: (pairingId, command, requestId) =>
        Effect.suspend(() => {
          sent.push({ pairingId, command })
          return pending((answer) => ({
            kind: 'request',
            pairingId,
            command,
            ...(requestId === undefined ? {} : { requestId }),
            ...answer,
          }))
        }),
      pushTokens: Stream.fromQueue(pushEvents),
      notificationTaps: Stream.fromQueue(taps),
      registerPush: (home, token) => pending((answer) => ({ kind: 'registerPush', home, token, ...answer })),
      reconcilePush: (homeId, profileId, activeIds) =>
        Effect.sync(() => {
          reconciled.push({ homeId, profileId, activeIds })
        }),
      fetchImage: (pairingId, source) =>
        pending<string, PhoneError | ImageRefusedError>((answer) => ({
          kind: 'fetchImage',
          pairingId,
          source,
          ...answer,
        })),
      openFile: (pairingId, link) =>
        Stream.callback<FileNews>((queue) =>
          Effect.acquireRelease(
            Effect.sync(() => {
              const opened: OpenedLink = {
                pairingId,
                link,
                tell: (news) => Queue.offerUnsafe(queue, news),
                open: true,
              }
              openedLinks.push(opened)
              return opened
            }),
            (opened) =>
              Effect.sync(() => {
                opened.open = false
              }),
          ).pipe(Effect.andThen(Effect.never)),
        ),
      readFile: (path, atMost) => pending((answer) => ({ kind: 'readFile', path, atMost, ...answer })),
      readFileBytes: (path, atMost) =>
        pending((answer) => ({ kind: 'readFileBytes', path, atMost, ...answer })),
      showFile: (how, { path, mediaType }) =>
        pending((answer) => ({ kind: 'showFile', how, path, mediaType, ...answer })),
      shareFile: ({ path, mediaType }) =>
        pending((answer) => ({ kind: 'shareFile', path, mediaType, ...answer })),
      keepDraft: (open, copy) =>
        Effect.sync(() => {
          drafts.delete(composerKey(open))
          if (copy !== null) drafts.set(composerKey(open), copy)
        }),
      keptDrafts: () => Effect.sync(() => [...drafts.values()]),
      keepComment: (_, id, comment) =>
        Effect.sync(() => {
          comments.delete(id)
          if (comment !== null && options.storageFails !== true) comments.set(id, comment)
          return options.storageFails !== true
        }),
      keptComments: () => Effect.sync(() => [...comments.values()]),
      keepReview: (_, plan, review) =>
        Effect.sync(() => {
          reviews.delete(plan)
          if (review !== null && options.storageFails !== true) reviews.set(plan, review)
          return options.storageFails !== true
        }),
      keptReviews: () => Effect.sync(() => [...reviews.values()]),
      forgetOldFiles: (pairings) => Effect.sync(() => void filesKeptFor.push(pairings.map(({ id }) => id))),
      copy: (text) => pending((answer) => ({ kind: 'copy', text, ...answer })),
      timing: (reps) => pending((answer) => ({ kind: 'timing', reps, ...answer })),
      watchArtifact: (pairingId, artifactId) =>
        Stream.unwrap(
          Effect.map(artifactChangesOf(pairingId, artifactId), (changes) => {
            artifactWatches.push(`open ${artifactId}`)
            return Stream.fromQueue(changes).pipe(
              Stream.ensuring(Effect.sync(() => artifactWatches.push(`close ${artifactId}`))),
            )
          }),
        ),
      openCard: (pairingId, instance, card, changes) =>
        Stream.suspend(() => {
          const drawing = cards.draw(pairingId, instance, card, changes)
          return Stream.callback<CardShown>((queue) =>
            Effect.acquireRelease(
              Effect.sync(() =>
                usingCards(pairingId, (hub) =>
                  drawing.on(hub, (view) => void Queue.offerUnsafe(queue, view)),
                ),
              ),
              (stop) => Effect.sync(stop),
            ).pipe(Effect.andThen(Effect.never)),
          ).pipe(Stream.ensuring(Effect.sync(drawing.done)))
        }),
      feedCard: (instance) => Effect.sync(() => cards.feed(instance)),
      wantCardData: (instance, wants) => Effect.sync(() => cards.want(instance, wants)),
      actOnCard: (instance, action) => Effect.sync(() => cards.act(instance, action)),
      readModuleData: (pairingId, module, names, from) =>
        Stream.callback<ModuleData | null>((queue) =>
          Effect.acquireRelease(
            Effect.sync(() =>
              usingCards(pairingId, (hub) =>
                hub.readData(module, names, from, (data) => void Queue.offerUnsafe(queue, data)),
              ),
            ),
            (stop) => Effect.sync(stop),
          ).pipe(Effect.andThen(Effect.never)),
        ),
      answerCard: (instance, answer) => Effect.sync(() => cards.answer(instance, answer)),
      keepWrite: (instance, path, value) => Effect.sync(() => cards.keep(instance, path, value)),
      keepMessage: (pairingId, id, text) => Effect.sync(() => onPhone.message(pairingId, id, text)),
      endMessage: (pairingId, instance, { id, text }, how) =>
        Effect.promise(() => {
          cards.answer(instance, { id, ...how })
          return onPhone.ended(pairingId, id, text, how, cards.isOpen(instance))
        }),
      confirm: (question) => Effect.orDie(pending((answer) => ({ kind: 'confirm', question, ...answer }))),
      watchSurface: (pairingId, surface) =>
        Stream.callback<SurfaceChange>((queue) => {
          const ofCard = cardSurface(surface)
          if (ofCard !== null)
            return Effect.acquireRelease(
              Effect.sync(() =>
                cardsOf(pairingId).watchSurface(ofCard, (nodes) =>
                  Queue.offerUnsafe(
                    queue,
                    nodes === null ? { status: 'closed' } : { status: 'open', title: '', nodes },
                  ),
                ),
              ),
              (stop) => Effect.sync(stop),
            ).pipe(Effect.andThen(Effect.never))
          const key = `${pairingId}/${surface}`
          const watchers = surfaceChanges.get(key) ?? new Set()
          surfaceChanges.set(key, watchers)
          const tell = (change: SurfaceChange) => Queue.offerUnsafe(queue, change)
          return Effect.acquireRelease(
            Effect.sync(() => {
              watchers.add(tell)
              surfaceWatches.push(`open ${surface}`)
            }),
            () =>
              Effect.sync(() => {
                watchers.delete(tell)
                surfaceWatches.push(`close ${surface}`)
              }),
          ).pipe(Effect.andThen(Effect.never))
        }),
      followChat: (pairingId, sessionId) =>
        Stream.callback<ChatView>(
          (queue) =>
            Effect.acquireRelease(
              Effect.sync(() => {
                const chat: FollowedChat = {
                  pairingId,
                  sessionId,
                  told: [],
                  show: (view) => Queue.offerUnsafe(queue, view),
                  open: true,
                }
                chats.push(chat)
                return chat
              }),
              (chat) =>
                Effect.sync(() => {
                  chat.open = false
                }),
            ).pipe(Effect.andThen(Effect.never)),
          { bufferSize: 1, strategy: 'sliding' },
        ),
      followedChat: (pairingId, sessionId) =>
        Effect.suspend(() => {
          const chat = chats.findLast(
            (candidate) =>
              candidate.open && candidate.pairingId === pairingId && candidate.sessionId === sessionId,
          )
          if (chat === undefined) return Effect.fail(new PhoneError({ message: 'this chat is not open' }))
          const ask = (
            asked: ChatAsked,
            what: Pick<
              Extract<Call, { kind: 'chat' }>,
              'answered' | 'stopped' | 'acted' | 'dismissed' | 'picked'
            > = {},
          ) =>
            new Promise<void>((succeed, fail) => {
              calls.push({ kind: 'chat', sessionId, asked, ...what, succeed, fail })
            })
          return Effect.succeed({
            sessionId,
            readOlder: () => void chat.told.push('readOlder'),
            unfold: (rowId) => void chat.told.push(`unfold ${rowId}`),
            fold: (rowId) => void chat.told.push(`fold ${rowId}`),
            readWaiting: () => void chat.told.push('readWaiting'),
            reopen: () => void chat.told.push('reopen'),
            answer: (call, answer) => ask('answer', { answered: { call, ...answer } }),
            stop: (target, requestId) => ask('stop', { stopped: { target, requestId } }),
            act: (call, act, requestId) => ask('act', { acted: { call, act, requestId } }),
            continue: () => ask('continue'),
            dismissFailure: (requestId, target) =>
              ask('dismissFailure', {
                dismissed: { requestId, ...(target === undefined ? {} : { target }) },
              }),
            pickModel: (requestId, pick) => ask('pickModel', { picked: { requestId, ...pick } }),
            look: (place) => void chat.told.push(`look ${place ?? 'latest'}`),
            readTree: () => void chat.told.push('readTree'),
          })
        }),
      attachTerminal: (pairingId, terminalId, request, sink): OpenTerminal => {
        const terminal: Terminal = { pairingId, terminalId, request, sink, input: [], closed: false }
        terminals.push(terminal)
        return {
          input: (data) => {
            terminal.input.push(data)
            return true
          },
          grant: () => {},
          resize: () => {},
          close: () => {
            terminal.closed = true
          },
        }
      },
      pickAttachments: (source, mode) =>
        pending((answer) => ({ kind: 'pickAttachments', source, mode, ...answer })),
      uploadAttachment: (pairingId, spec) =>
        Stream.callback<UploadNews>((queue) =>
          Effect.acquireRelease(
            Effect.sync(() => {
              const active: ActiveUpload = {
                pairingId,
                owner: spec.owner,
                attachmentId: spec.attachmentId,
                name: spec.name,
                size: spec.size,
                isImage: spec.isImage,
                localPath: spec.localPath,
                aborted: false,
                done: false,
                progress: (sent, total = spec.size) =>
                  Effect.andThen(
                    Effect.sync(() => {
                      Queue.offerUnsafe(queue, { _tag: 'Progress', sent, total })
                    }),
                    TestHost.settle,
                  ),
                finish: (result = {}) =>
                  Effect.andThen(
                    Effect.sync(() => {
                      active.done = true
                      Queue.offerUnsafe(queue, {
                        _tag: 'Uploaded',
                        result: {
                          attachmentId: spec.attachmentId,
                          bytes: result.bytes ?? spec.size,
                          mediaType:
                            result.mediaType ?? (spec.isImage ? 'image/png' : 'application/octet-stream'),
                          ...(result.width !== undefined ? { width: result.width } : {}),
                          ...(result.height !== undefined ? { height: result.height } : {}),
                        },
                      })
                    }),
                    TestHost.settle,
                  ),
                fail: (message, refused = false) =>
                  Effect.andThen(
                    Effect.sync(() => {
                      active.done = true
                      Queue.offerUnsafe(queue, { _tag: 'Failed', message, refused })
                    }),
                    TestHost.settle,
                  ),
              }
              uploads.push(active)
              return active
            }),
            (active) =>
              Effect.sync(() => {
                if (!active.done) active.aborted = true
              }),
          ).pipe(Effect.andThen(Effect.never)),
        ),
      bringChatFile: (pairingId, sessionId, attachmentId) =>
        Stream.callback<BringNews>((queue) =>
          Effect.acquireRelease(
            Effect.sync(() => {
              const active: ActiveBring = {
                pairingId,
                sessionId,
                attachmentId,
                aborted: false,
                done: false,
                finish: (path) =>
                  Effect.andThen(
                    Effect.sync(() => {
                      active.done = true
                      Queue.offerUnsafe(queue, { _tag: 'Brought', path })
                    }),
                    TestHost.settle,
                  ),
                fail: (message, refused = false) =>
                  Effect.andThen(
                    Effect.sync(() => {
                      active.done = true
                      Queue.offerUnsafe(queue, { _tag: 'Failed', message, refused })
                    }),
                    TestHost.settle,
                  ),
              }
              brings.push(active)
              return active
            }),
            (active) =>
              Effect.sync(() => {
                if (!active.done) active.aborted = true
              }),
          ).pipe(Effect.andThen(Effect.never)),
        ),
      discardAttachment: (pairingId, attachmentId) =>
        Effect.sync(() => {
          discarded.push({ pairingId, attachmentId })
          return discardOutcomes.get(attachmentId)?.shift() ?? 'done'
        }),
      removeUpload: (localPath) =>
        Effect.sync(() => {
          removedUploads.push(localPath)
        }),
      readUploadDataUrl: (localPath, _size, mediaType) =>
        Effect.suspend(() => {
          const failure = uploadReadFailures.get(localPath)
          if (failure !== undefined) return Effect.fail(new PhoneError({ message: failure }))
          const preset = uploadDataUrls.get(localPath)
          return Effect.succeed(
            preset ?? `data:${mediaType};base64,${toBase64(new TextEncoder().encode(localPath))}`,
          )
        }),
      cachedLogo: (hash) => Effect.sync(() => cachedLogos.get(hash) ?? null),
      saveLogo: (hash, pngBase64) =>
        Effect.sync(() => {
          if (pngBase64.length === 0) return null
          const uri = `data:image/png;base64,${pngBase64}`
          cachedLogos.set(hash, uri)
          return uri
        }),
    })

    const host = Layer.succeed(Native.Host, {
      focus: (node) => {
        focused.push(String(node.props['accessibilityLabel']))
      },
      blur: () => {},
      scrollTo: () => {},
      scrollToEnd: () => {
        endScrolls.count += 1
      },
      measure: () => wholeWindow,
      command: (node, name, args) => {
        if (name === 'postMessage') posted.push({ node, message: JSON.parse(String(args?.[0])) })
        if (name === 'injectJavaScript') injected.push(String(args?.[0]))
      },
      accessibilityEvent: () => {},
    })

    const standing = Layer.succeed(OnScreen, (node) => boxes.get(String(node.props['testID'])) ?? wholeWindow)

    yield* TestClock.setTime(now)
    const device = yield* TestDevice.TestDevice
    const native = yield* Native.Device
    const keyboard = Effect.provideService(Keyboard.get, Native.Device, native)
    yield* keyboard
    const app = AppNoDeps.pipe(
      Component.provide(
        Layer.mergeAll(appLayers, host, standing).pipe(Layer.provideMerge(Layer.succeed(Phone, phone))),
      ),
    )
    const play = yield* Play.make(app, yield* NativeRouter.props(AppRoute))

    const settle = TestHost.settle
    const linkEvent = (pairingId: string, event: LinkEvent) =>
      linkOf(pairingId).pipe(
        Effect.tap((link) => Queue.offer(link, event)),
        Effect.andThen(settle),
      )

    const take = <K extends Call['kind']>(
      kind: K,
      matching: (call: Extract<Call, { kind: K }>) => boolean = () => true,
    ): Extract<Call, { kind: K }> => {
      const index = calls.findIndex(
        (call) => call.kind === kind && matching(call as Extract<Call, { kind: K }>),
      )
      if (index < 0)
        throw new Error(`no pending ${kind}; pending: ${JSON.stringify(calls.map(describeCall))}`)
      return calls.splice(index, 1)[0] as Extract<Call, { kind: K }>
    }

    const answer = <A>(call: Pending<A>, value: A) =>
      Effect.andThen(
        Effect.sync(() => call.succeed(value)),
        settle,
      )
    const refuse = (call: Pending<never> | Pending<any>, message: string) =>
      Effect.andThen(
        Effect.sync(() => call.fail(sendingFailure(message))),
        settle,
      )

    let requestCount = 0
    const reply = (event: Record<string, unknown>) =>
      ({ ...event, request_id: `r-${++requestCount}` }) as Reply

    const home = (pairing: Pairing) => ({
      welcome: (
        api = 9,
        names: { homeName?: string; profileName?: string; pushPrefs?: HomeGatewayPushPrefs } = {},
      ) =>
        linkEvent(pairing.id, {
          _tag: 'Welcomed',
          api,
          homeName: names.homeName ?? pairing.homeName,
          profileName: names.profileName ?? pairing.profileName,
          ...(names.pushPrefs ? { pushPrefs: names.pushPrefs } : {}),
        }),
      pushPrefs: (pushPrefs: HomeGatewayPushPrefs) => linkEvent(pairing.id, { _tag: 'PushPrefs', pushPrefs }),
      sessions: (
        sessions: ReadonlyArray<QueueSession>,
        crewBetweenSessions: ReadonlyArray<CrewMemberBetweenSessions> = [],
        forBots: ReadonlyArray<QueueSession> = [],
        board = false,
        queueHoldsAsks = false,
        queueOrder: HomeGatewayQueueOrder | null = null,
        queueFolds = false,
      ) =>
        linkEvent(pairing.id, {
          _tag: 'Sessions',
          sessions: sessions.map(gatewaySession),
          crewBetweenSessions: crewBetweenSessions.map(gatewayMember),
          forBots: forBots.map(gatewaySession),
          board,
          queueHoldsAsks,
          queueOrder,
          queueFolds,
        }),
      /** The sessions of a home with Queue v2 on. */
      queue: (sessions: ReadonlyArray<QueueSession>): Effect.Effect<void, any, any> =>
        home(pairing).sessions(sessions, [], [], false, true),
      /** The sessions of a home that also orders its queue, as `order` says. */
      ordered: (
        sessions: ReadonlyArray<QueueSession>,
        order: HomeGatewayQueueOrder,
        folds = false,
        crewBetweenSessions: ReadonlyArray<CrewMemberBetweenSessions> = [],
      ): Effect.Effect<void, any, any> =>
        home(pairing).sessions(sessions, crewBetweenSessions, [], false, true, order, folds),
      asks: (asks: ReadonlyArray<PhoneAsk>) =>
        linkEvent(pairing.id, { _tag: 'Asks', asks: asks.map(gatewayAsk) }),
      garden: (seeds: ReadonlyArray<GardenSeed>) =>
        linkEvent(pairing.id, { _tag: 'Garden', seeds: seeds.map(gatewaySeed) }),
      drafts: (...drafts: ReadonlyArray<HomeGatewayChatDraft>) =>
        linkEvent(pairing.id, { _tag: 'ChatDrafts', drafts }),
      draft: (draft: HomeGatewayChatDraft) => linkEvent(pairing.id, { _tag: 'ChatDraftChanged', draft }),
      seedChanged: (seedId: string) => linkEvent(pairing.id, { _tag: 'SeedChanged', seedId }),
      reviewChanged: (plan: HomeGatewayPlan) => linkEvent(pairing.id, { _tag: 'PlanReviewChanged', plan }),
      artifactChanged: (
        artifactId: string,
        change: Omit<ArtifactChange, 'receiver'> & { readonly receiver?: boolean },
      ) =>
        artifactChangesOf(pairing.id, artifactId).pipe(
          Effect.tap((changes) => Queue.offer(changes, { ...change, receiver: change.receiver ?? false })),
          Effect.andThen(settle),
        ),
      /** The home sends what a module of a card in view is now, or what changed of it. */
      moduleChanged: (event: { readonly module: string; readonly [field: string]: unknown }) =>
        Effect.andThen(
          Effect.sync(() =>
            cardsOf(pairing.id).changed({
              event: 'module_changed',
              reset: false,
              changes: [],
              ...event,
            } as HomeGatewayModuleChanged),
          ),
          settle,
        ),
      surfaceChanged: (surface: string, change: SurfaceChange) =>
        Effect.andThen(
          Effect.sync(() => {
            for (const tell of surfaceChanges.get(`${pairing.id}/${surface}`) ?? []) tell(change)
          }),
          settle,
        ),
      offline: () => {
        cardsOf(pairing.id).lost()
        return linkEvent(pairing.id, { _tag: 'HomeOffline' })
      },
      lost: (reason: string) => {
        cardsOf(pairing.id).lost()
        return linkEvent(pairing.id, { _tag: 'Lost', reason })
      },
      closed: (reason: string, revoked = false) => linkEvent(pairing.id, { _tag: 'Closed', reason, revoked }),
      request: (cmd: string, matching: (command: HomeCommand) => boolean = () => true) =>
        take(
          'request',
          (call) => call.pairingId === pairing.id && call.command.cmd === cmd && matching(call.command),
        ),
    })

    const texts = (locator: Locator.Locator) =>
      Effect.andThen(
        settle,
        Effect.sync(() => play.root.all(onScreen(locator)).map((node) => Locator.textOf(node as never))),
      )

    const animate = Effect.andThen(
      Effect.sync(() => {
        const animated = play.root.all({
          description: 'animated',
          all: (root) =>
            Locator.elements(root).filter(
              (node) =>
                (node as { handlers?: Record<string, unknown> }).handlers?.['animationEnd'] !== undefined,
            ),
        })
        for (const node of animated) {
          if ('fire' in node && typeof node.fire === 'function') {
            Locator.fire(node as Locator.Firable, 'animationEnd', {})
          }
        }
      }),
      settle,
    )

    return {
      play,
      device,
      settle,
      home,
      online: (...pairings: ReadonlyArray<Pairing>) =>
        Effect.forEach(pairings, (pairing) =>
          home(pairing)
            .sessions([])
            .pipe(Effect.andThen(home(pairing).garden([]))),
        ),
      press: (locator: Locator.Locator) => Effect.andThen(play.fire(onScreen(locator), 'press', {}), animate),
      window: (width: number) =>
        Effect.andThen(
          play.fire(testId('window'), 'layout', { layout: { x: 0, y: 0, width, height: 834 } }),
          settle,
        ),
      keyboardOpen: Effect.map(keyboard, (shown) => shown !== undefined),
      pressMidSlide: (locator: Locator.Locator) =>
        Effect.andThen(play.fire(onScreen(locator), 'press', {}), settle),
      endSlides: animate,
      type: (locator: Locator.Locator, value: string) =>
        Effect.andThen(play.fire(onScreen(locator), 'input', { value }), animate),
      fire: (locator: Locator.Locator, event: string, payload: unknown) =>
        Effect.andThen(play.fire(onScreen(locator), event, payload), animate),
      expect: (locator: Locator.Locator) => play.expect(onScreen(locator)),
      expectIgnored: () => play.expectIgnored(),
      texts,
      all: (locator: Locator.Locator) =>
        Effect.andThen(
          settle,
          Effect.sync(() => play.root.all(onScreen(locator))),
        ),
      links: () => linkLog,
      prop: (locator: Locator.Locator, name: string) =>
        Effect.andThen(
          settle,
          Effect.sync(() => {
            const found = play.root.all(onScreen(locator))
            if (found.length !== 1)
              throw new Error(`expected one ${locator.description}, found ${found.length}`)
            return found[0]!.props?.[name]
          }),
        ),
      screenHeader: () =>
        Effect.andThen(
          settle,
          Effect.sync(
            () => play.root.all(onScreen(role('header'))).map((node) => Locator.textOf(node as never))[0],
          ),
        ),
      take,
      answer,
      refuse,
      reply,
      replyTo: (call: Extract<Call, { kind: 'request' }>, event: Record<string, unknown>) =>
        answer(call, reply(event)),
      seedDetail: (
        call: Extract<Call, { kind: 'request' }>,
        detail: SeedDetail,
        extra?: { readonly bodySha256?: string; readonly bodyDocSha256?: string },
      ) => answer(call, gatewayDetail(detail, `r-${++requestCount}`, extra) as Reply),
      refuseChat: (call: Extract<Call, { kind: 'chat' }>, message: string) =>
        Effect.andThen(
          Effect.sync(() => call.fail(new ChatRefused(message))),
          settle,
        ),
      refuseImage: (call: Extract<Call, { kind: 'fetchImage' }>, message: string) =>
        Effect.andThen(
          Effect.sync(() => call.fail(new ImageRefusedError({ message }))),
          settle,
        ),
      pending: () => calls.map(describeCall),
      sent: (cmd?: string) => sent.filter((entry) => cmd === undefined || entry.command.cmd === cmd),
      reconciled: () => reconciled,
      saves: () => saves,
      afterSettling: () => afterSettling,
      failSaves: (message: string | null) => {
        saveFailure = message
      },
      pushToken: (token: PushToken) =>
        Effect.andThen(
          Effect.sync(() => Queue.offerUnsafe(pushEvents, { _tag: 'Token', token })),
          settle,
        ),
      refusePush: (message: string) =>
        Effect.andThen(
          Effect.sync(() => Queue.offerUnsafe(pushEvents, { _tag: 'Refused', message })),
          settle,
        ),
      tap: (tap: PushTap) =>
        Effect.andThen(
          Effect.sync(() => Queue.offerUnsafe(taps, tap)),
          settle,
        ),
      terminals: () => terminals,
      page: (pairing: Pairing, terminalId: string, message: object) =>
        Effect.andThen(
          Effect.sync(() =>
            deliverWebViewMessage(islandName(pairing.id, terminalId), JSON.stringify(message)),
          ),
          settle,
        ),
      artifactPage: (data: string) =>
        Effect.andThen(
          settle,
          Effect.sync(() => {
            const [view] = play.root.all(onScreen(testId('artifact')))
            deliverWebViewMessage(view?.props?.['messagingModuleName'], data)
          }),
        ).pipe(Effect.andThen(settle)),
      posted: () => posted.map((entry) => entry.message),
      injected: () => injected,
      artifactWatches: () => artifactWatches,
      surfaceWatches: () => surfaceWatches,
      /** What the native views of cards were given to read, in order. */
      fed: () => fed.map((entry) => entry.fed),
      cardAnswers: () => cardAnswers,
      /** What presses had the screens of cards do, in order. */
      cardActions: () => cardActions,
      /** What the phone keeps of modules' screens until the home has it. */
      disk: () => [...disk],
      saved: () => [...savedFiles],
      /** What the phone told the person outside the screens. */
      notices: () => notices,
      /** A hidden screen saves something. */
      hiddenWrites: (instance: string, writes: ReadonlyArray<unknown>) =>
        Effect.andThen(
          Effect.sync(() => cards.hiddenWrites(instance, JSON.stringify(writes))),
          settle,
        ),
      /** The native views of cards that hold data now. */
      cardViews: () => cardViews.size,
      /** Says where a view stands on the screen, by its testID, for what measures it. */
      stands: (id: string, box: Box) => Effect.sync(() => void boxes.set(id, box)),
      openedLinks: () => openedLinks,
      uploads: () => uploads,
      brings: () => brings,
      discarded: () => discarded,
      failDiscard: (attachmentId: string, outcome: 'lost' | 'refused') => {
        const queued = discardOutcomes.get(attachmentId) ?? []
        queued.push(outcome)
        discardOutcomes.set(attachmentId, queued)
      },
      removedUploads: () => removedUploads,
      setUploadDataUrl: (localPath: string, dataUrl: string) => {
        uploadDataUrls.set(localPath, dataUrl)
      },
      failUploadDataUrl: (localPath: string, message: string | null) => {
        if (message === null) uploadReadFailures.delete(localPath)
        else uploadReadFailures.set(localPath, message)
      },
      filesKeptFor: () => filesKeptFor,
      tellFile: (news: FileNews) =>
        Effect.andThen(
          settle,
          Effect.sync(() => {
            const opened = openedLinks.findLast(({ open }) => open)
            if (opened === undefined) throw new Error('no file is on its way')
            opened.tell(news)
          }),
        ).pipe(Effect.andThen(settle)),
      chats: () => chats,
      drafts: () => [...drafts.values()],
      comments: () => [...comments.values()],
      reviews: () => [...reviews],
      endScrolls: () => endScrolls.count,
      /** The labels of the inputs the app gave the keyboard to, in order. */
      focused: () => focused,
      showChat: (view: ChatView) =>
        Effect.andThen(
          settle,
          Effect.sync(() => {
            const chat = chats.findLast(({ open }) => open)
            if (chat === undefined) throw new Error('no chat is open')
            chat.show(view)
          }),
        ).pipe(Effect.andThen(settle)),
    }
  })

export const htmlIn = (w: World, locator: Locator.Locator) =>
  Effect.map(w.prop(Locator.inside(locator, Locator.tag('html-webview')), 'html'), String)

export const galleryIn = (w: World) =>
  Effect.map(htmlIn(w, testId('zoom')), (html): unknown =>
    JSON.parse(/<script type="application\/json" id="gallery">(.*?)<\/script>/s.exec(html)?.[1] ?? 'null'),
  )

export const loadsAskImage =
  (src: string, askId?: string) =>
  ({ source }: Extract<Call, { kind: 'fetchImage' }>): boolean =>
    source.cmd === 'ask_image' && source.src === src && (askId === undefined || source.ask_id === askId)

const describeCall = (call: Call) => {
  switch (call.kind) {
    case 'request':
      return { kind: call.kind, pairingId: call.pairingId, command: call.command }
    case 'loadPairings':
    case 'scan':
      return { kind: call.kind }
    case 'pair':
      return { kind: call.kind, code: call.code }
    case 'registerPush':
      return { kind: call.kind, home: call.home, token: call.token }
    case 'fetchImage':
      return { kind: call.kind, pairingId: call.pairingId, source: call.source }
    case 'confirm':
      return { kind: call.kind, question: call.question }
    case 'copy':
      return { kind: call.kind, text: call.text }
    case 'readFile':
    case 'readFileBytes':
      return { kind: call.kind, path: call.path }
    case 'showFile':
      return { kind: call.kind, how: call.how, path: call.path, mediaType: call.mediaType }
    case 'shareFile':
      return { kind: call.kind, path: call.path, mediaType: call.mediaType }
    case 'chat':
      return { kind: call.kind, sessionId: call.sessionId, asked: call.asked, answered: call.answered }
    case 'timing':
      return { kind: call.kind, reps: call.reps }
    case 'pickAttachments':
      return { kind: call.kind, source: call.source, mode: call.mode }
  }
}

export type World = Effect.Success<ReturnType<typeof makeWorld>>

const coveredScreen = (node: unknown) => {
  for (
    let at = node as { props?: Record<string, unknown>; parent?: unknown } | undefined;
    at;
    at = at.parent as typeof at
  )
    if (at.props?.['accessibilityElementsHidden'] === true) return true
  return false
}

const onScreen = (locator: Locator.Locator): Locator.Locator => ({
  description: locator.description,
  all: (root) => locator.all(root).filter((node) => !coveredScreen(node)),
})

const nativeHost = (os: 'ios' | 'android') => {
  const host = TestHost.makeHost()
  return {
    ...host,
    createElement: (tag: string) => Object.assign(host.createElement(tag), { host: { os } }),
    runsMounts: true,
  }
}

/** The test host lays nothing out, so each view it measures fills TestDevice's 390 × 844 window. */
const wholeWindow = { x: 0, y: 0, width: 390, height: 844 }

type TreeNode = { readonly handlers?: Record<string, unknown>; readonly parent?: TreeNode }

/** Tells the views around `on` their size, without which a screen comes and goes with no slide. */
export const layOutViewsAround = (w: World, on: Locator.Locator, width = wholeWindow.width) =>
  Effect.gen(function* () {
    const [node] = yield* w.all(on)
    const listening: Array<TreeNode> = []
    for (let view = node as TreeNode | undefined; view; view = view.parent)
      if (view.handlers?.['layout']) listening.push(view)
    for (const view of listening)
      yield* w.fire({ description: 'a view around it', all: () => [view as never] }, 'layout', {
        layout: { ...wholeWindow, width },
      })
  })

export const phone = <E>(options: Options, body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
  Effect.gen(function* () {
    const w = yield* makeWorld(options)
    yield* body(w)
  }).pipe(
    Effect.scoped,
    Effect.provide(
      Renderer.layer(nativeHost(options.platform ?? 'android')).pipe(
        Layer.provideMerge(NativeRouter.layer({ routes: AppRoute })),
        Layer.provideMerge(TestDevice.layer(options.platform ?? 'android')),
        Layer.provideMerge(TestHost.layer()),
      ),
    ),
  )
