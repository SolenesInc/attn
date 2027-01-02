import { Pressable } from '@effect/ui-native/kit'
import {
  backgroundCount,
  backgroundKey,
  liveCount,
  liveKey,
  taskSaid,
  works,
  type LiveWork,
} from 'attn-phone-core/chat/live'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatBackgroundTask } from 'attn-phone-core/chat/rows.generated'
import { callSaid, callSubject, callVerb, clockOrWeekday } from 'attn-phone-core/chat/words'
import { AppMessage } from '../model'
import { monospace } from '../monospace'
import type { ChatPalette, H } from '../ui'
import { CallActions, type Acting } from './CallActions'
import { Elapsed } from './Clocks'
import { Icon, Spinner, callIcon } from './Marks'
import { Chevron } from './Rows'

type Live = {
  readonly chat: Pick<ChatView, 'state' | 'waiting'>
  readonly work: LiveWork
  readonly stopping: boolean
  readonly opened: ReadonlySet<string>
  /** Whether the card leaves its room to the keyboard. */
  readonly brief: boolean
  readonly now: number
  readonly acting: Acting
}

const headLine = { flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 32 } as const
const line = { flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 26 } as const
const listHeight = 220
/** The room that the messages keep beside the card: a program's two buttons, 178 points tall at iOS's largest text. */
export const leastFeed = 178

const Words = (h: H, color: string) => h.text.prop('numberOfLines', 1).style({ fontSize: 13, color })

const Head = (h: H, color: string) => h.text.style({ fontSize: 14, flexShrink: 0, color })

const statusOf = ({ chat, stopping }: Live) => {
  const { state } = chat
  if (state === undefined || (!works(chat) && !stopping)) return undefined
  if (stopping) return { said: 'Stopping', since: state.stoppingSince, rings: false }
  if (chat.waiting.calls.length > 0) return undefined
  if (state.status === 'compacting') return { said: 'Compacting', since: state.since, rings: false }
  return state.bot === true ? undefined : { said: 'Working', since: state.since, rings: true }
}

const CurrentCall = (h: H, palette: ChatPalette, call: NonNullable<LiveWork['current']>) => {
  const said = callSaid(call)
  return h.view
    .key('current')
    .style(line)
    .children(
      Icon(h, callIcon(call), 15, palette.muted),
      said === undefined ? Words(h, palette.muted).children(callVerb(call)) : null,
      said === undefined
        ? Words(h, palette.muted)
            .prop('ellipsizeMode', call.kind === 'read' || call.kind === 'edit' ? 'head' : 'tail')
            .style({ ...monospace, flex: 1, fontSize: 12.5, color: palette.muted })
            .children(callSubject(call))
        : Words(h, palette.muted).style({ flex: 1, fontSize: 13, color: palette.muted }).children(said),
      call.status === 'failed'
        ? Icon(h, 'failed', 14, palette.error).prop('accessibilityLabel', 'Failed')
        : null,
    )
}

const sectionId = { [liveKey]: 'chat-live-line', [backgroundKey]: 'chat-background' }

const Section = (
  h: H,
  key: typeof liveKey | typeof backgroundKey,
  open: boolean | undefined,
  first: boolean,
  palette: ChatPalette,
  children: ReadonlyArray<any>,
) => {
  const look = {
    paddingTop: 5,
    paddingBottom: 7,
    paddingHorizontal: 12,
    borderTopWidth: first ? 0 : 1,
    borderTopColor: palette.line,
  }
  return open === undefined
    ? h.view
        .key(key)
        .prop('testID', sectionId[key])
        .style(look)
        .children(...children)
    : Pressable(h, {
        onPress: AppMessage.PressedChatFold({ key }),
        props: { pressedStyle: { opacity: 0.6 } },
      })
        .key(key)
        .prop('testID', sectionId[key])
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityState', { expanded: open })
        .style(look)
        .children(...children)
}

const LiveSection = (
  h: H,
  palette: ChatPalette,
  live: Live,
  status: NonNullable<ReturnType<typeof statusOf>>,
) => {
  const { work, brief, opened } = live
  const count = liveCount(work)
  const open = count === '' ? undefined : opened.has(liveKey)
  const { said, since, rings } = status
  const color = rings || said === 'Compacting' ? palette.working : palette.muted
  return Section(h, liveKey, open, true, palette, [
    h.view
      .key('head')
      .style(headLine)
      .children(
        rings ? Spinner(h, palette, 13) : null,
        Elapsed(h, { key: `${said}/${since}`, props: { said, since: since ?? null, color } }),
        h.view.style({ flex: 1 }),
        work.failed > 0 ? Words(h, palette.error).children(`${work.failed} failed`) : null,
        count === ''
          ? null
          : Words(h, palette.muted)
              .style({ flexShrink: 1, fontSize: 13, color: palette.muted })
              .children(count),
        open === undefined ? null : Chevron(h, palette, open),
      ),
    brief || work.latestThought === ''
      ? null
      : h.view
          .key('thought')
          .style(line)
          .children(
            Icon(h, 'reasoning', 15, palette.muted),
            Words(h, palette.muted)
              .style({ flex: 1, fontSize: 13, color: palette.muted })
              .children(work.latestThought),
          ),
    brief || work.current === undefined ? null : CurrentCall(h, palette, work.current),
  ])
}

const taskIcon = { command: 'execute', agent: 'agent', other: 'other' } as const

const since = (task: ChatBackgroundTask, now: number) =>
  task.since === undefined ? undefined : `since ${clockOrWeekday(task.since, now)}`

const Task = (
  h: H,
  palette: ChatPalette,
  task: ChatBackgroundTask,
  aside: string | undefined,
  acting: Acting | undefined,
) => {
  const said = Words(h, palette.muted).children(taskSaid(task))
  const beside =
    aside === undefined
      ? null
      : Words(h, palette.muted)
          .style({ fontSize: 12, color: palette.muted, fontVariant: ['tabular-nums'] })
          .children(aside)
  const actions = acting && CallActions(h, palette, acting, { ...task, said: taskSaid(task) })
  return h.view
    .key(task.id)
    .prop('testID', 'chat-background-task')
    .style(actions ? { ...line, paddingVertical: 4 } : line)
    .children(
      Icon(h, taskIcon[task.kind], 15, palette.muted),
      ...(actions
        ? [h.view.key('said').style({ flex: 1 }).children(said, beside), actions]
        : [said.style({ flex: 1, fontSize: 13, color: palette.muted }), beside]),
    )
}

const Background = (
  h: H,
  palette: ChatPalette,
  { opened, brief, now, acting }: Live,
  tasks: ReadonlyArray<ChatBackgroundTask>,
  alone: boolean,
) => {
  const only = tasks.length === 1 ? tasks[0]! : undefined
  const open = only === undefined ? opened.has(backgroundKey) : undefined
  const color = alone ? palette.working : palette.muted
  const aside = only ? since(only, now) : alone ? backgroundCount(tasks) : undefined
  const newest = only ?? (alone && !open ? tasks.at(-1) : undefined)
  return [
    Section(h, backgroundKey, open, alone, palette, [
      h.view
        .key('head')
        .style(headLine)
        .children(
          Icon(h, 'background', 15, color),
          Head(h, color).children(alone ? 'Running in the background' : `${tasks.length} in the background`),
          h.view.style({ flex: 1 }),
          aside === undefined ? null : Words(h, palette.muted).children(aside),
          open === undefined ? null : Chevron(h, palette, open),
        ),
      brief || newest === undefined ? null : Task(h, palette, newest, undefined, only && acting),
    ]),
    open && !brief
      ? h.scroll
          .key('background-list')
          .prop('testID', 'chat-background-list')
          .prop('nestedScrollEnabled', true)
          .style({ maxHeight: listHeight, flexGrow: 0 })
          .prop('contentContainerStyle', { paddingLeft: 36, paddingRight: 12, paddingBottom: 6 })
          .children(...tasks.map((task) => Task(h, palette, task, since(task, now), acting)))
      : null,
  ]
}

/** What the chat does now and what it runs in the background, above the message box. */
export const LiveCard = (h: H, palette: ChatPalette, live: Live) => {
  const status = statusOf(live)
  const tasks = live.chat.state?.background ?? []
  const showsTasks = tasks.length > 0 && !(live.brief && status !== undefined)
  if (status === undefined && !showsTasks) return null
  return h.scroll
    .key('live')
    .prop('testID', 'chat-live')
    .style({
      flexGrow: 0,
      flexShrink: 1,
      marginHorizontal: 12,
      marginBottom: 8,
      borderWidth: 1,
      borderColor: palette.line,
      borderRadius: 16,
      backgroundColor: palette.surface,
    })
    .children(
      status === undefined ? null : LiveSection(h, palette, live, status),
      ...(showsTasks ? Background(h, palette, live, tasks, status === undefined) : []),
    )
}
