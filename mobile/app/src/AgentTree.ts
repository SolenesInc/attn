import { Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import { hasOwnRow, nameOf, type TreeAgent, type TreeRow } from 'attn-phone-core/agentTree'
import type { DelegationRole, Home, QueueSession } from 'attn-phone-core/queue'
import { AgentMark } from './AgentTrack'
import { Icon } from './chat/Marks'
import { AppMessage, type OwnerModel } from './model'
import { copyActions, type Reference } from './Reference'
import { roleMark, RoleMarkView } from './RoleMark'
import { stateLabel } from './stateLabel'
import { Main, Row, Title, type ChatPalette, type H } from './ui'

const rowStart = 14
const markSize = 24
const widestStep = 22
const columnsWidth = 110
const lineWidth = 1.5

/** How far each level stands to the right of the one above it, so that the deepest name keeps its room. */
export const stepOf = (rows: ReadonlyArray<TreeRow<unknown>>): number =>
  Math.min(widestStep, columnsWidth / rows.reduce((most, { depth }) => Math.max(most, depth), 1))

/** Where a row stands in its tree, and whether the next row belongs to the same branch. */
export type Stand = Pick<TreeRow<unknown>, 'depth' | 'through' | 'hasBelow'> & {
  readonly step: number
  readonly goesOn: boolean
}

export const standOf = (rows: ReadonlyArray<TreeRow<unknown>>, index: number, step: number): Stand => {
  const { depth, through, hasBelow } = rows[index]!
  return { depth, through, hasBelow, step, goesOn: (rows[index + 1]?.depth ?? 0) > 0 }
}

const standStyle = ({ depth, step, goesOn }: Stand) => ({
  paddingLeft: rowStart + depth * step,
  ...(goesOn ? { borderBottomWidth: 0 } : {}),
})

const BranchLines = (h: H, palette: ChatPalette, { depth, through, hasBelow, step }: Stand) => {
  const columnAt = (level: number) => rowStart + level * step + (markSize - lineWidth) / 2
  const line = (key: string, level: number) =>
    h.view.key(key).style({ position: 'absolute', left: columnAt(level), top: 0, bottom: 0 })
  return [
    ...through.map((level) =>
      line(`through/${level}`, level).style({ width: lineWidth, backgroundColor: palette.branch }),
    ),
    ...(depth === 0
      ? []
      : [
          line('turns', depth - 1).style({
            bottom: '50%',
            width: Math.max(2 * lineWidth, step - markSize / 2),
            borderColor: palette.branch,
            borderLeftWidth: lineWidth,
            borderBottomWidth: lineWidth,
            borderBottomLeftRadius: 6,
          }),
        ]),
    ...(hasBelow
      ? [
          line('below', depth).style({
            top: '50%',
            marginTop: markSize / 2 + 1,
            width: lineWidth,
            backgroundColor: palette.branch,
          }),
        ]
      : []),
  ]
}

export const showsChain = (home: Home, session: QueueSession): boolean =>
  home.queueOrder !== null && !hasOwnRow(session)

/** The role of an agent, or the sign of a tree without one, which opens the chain of agents that it belongs to. */
export const ChainMark = (h: H, palette: ChatPalette, home: Home, session: QueueSession, live: boolean) => {
  const mark = roleMark(null, session.delegationRole)
  const label = `Show agent chain for ${nameOf(session)}`
  return Pressable(h, {
    onPress: AppMessage.PressedAgentChain({ pairingId: home.pairing.id, sessionId: session.id }),
    props: { hitSlop: 14, pressedStyle: { opacity: 0.5 } },
  })
    .key('chain')
    .prop('testID', 'agent-chain')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', mark === null ? label : `${mark.label} · ${label}`)
    .children(
      mark === null
        ? Icon(h, 'tree', 15, live ? palette.muted : palette.offline)
        : RoleMarkView(h, palette, mark, live),
    )
}

/** Lets a screen reader open the chain from a row, which it reads as one button, and copy the id of an unnamed one. */
export const chainAction = <B extends Native.ViewElement<AppMessage, any, any, any>>(
  element: B,
  home: Home,
  session: QueueSession,
  unnamed: Reference | null,
): B => {
  const copies = unnamed === null ? [] : copyActions(unnamed.target)
  return element
    .prop('accessibilityActions', [{ name: 'chain', label: 'Show agent chain' }, ...copies])
    .on('accessibilityAction', ({ actionName }: Native.AccessibilityActionPayload) =>
      unnamed !== null && actionName === 'copy'
        ? AppMessage.PressedCopyReference({ target: unnamed.target, at: null })
        : AppMessage.PressedAgentChain({ pairingId: home.pairing.id, sessionId: session.id }),
    ) as B
}

/** A session that only stopped is idle. It waits for the user while the queue holds it. */
const stateOf = (session: QueueSession, live: boolean) => {
  if (!live) return 'offline'
  return session.state === 'waiting' && session.needsYou === null
    ? stateLabel.idle
    : stateLabel[session.state]
}

export const agentName = (shown: TreeAgent): string =>
  shown.kind === 'closed' ? shown.agent.title || shown.agent.id : nameOf(shown.row.session)

export const agentState = (shown: TreeAgent): string =>
  shown.kind === 'closed' ? 'closed' : stateOf(shown.row.session, shown.row.live)

/** An agent of a chain. */
export const TreeAgentRow = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  { shown, startedBy }: TreeRow<TreeAgent>,
  stand: Stand,
  isHere: boolean,
  press: AppMessage | undefined,
) => {
  const look: {
    readonly role: DelegationRole | null
    readonly sign: ReturnType<typeof AgentMark> | ReturnType<typeof Icon>
  } =
    shown.kind === 'closed'
      ? {
          role: shown.agent.delegationRole,
          sign: Icon(h, 'agent', markSize - 4, palette.offline),
        }
      : {
          role: shown.row.session.delegationRole,
          sign: AgentMark(
            h,
            palette,
            owner,
            shown.row.session,
            shown.row.live,
            markSize,
            isHere ? palette.line : palette.surface,
          ),
        }
  const mark = roleMark(null, look.role)
  const under = [look.role?.name, startedBy === null ? null : `from ${startedBy}`].filter(Boolean).join(' · ')
  return Row(h, palette, shown.key, press, 'tree-agent', isHere)
    .style(standStyle(stand))
    .children(
      ...BranchLines(h, palette, stand),
      h.view
        .key('sign')
        .style({ width: markSize, height: markSize, alignItems: 'center', justifyContent: 'center' })
        .children(look.sign),
      Main(h)
        .key('main')
        .children(
          Title(h, palette, isHere ? palette.text : palette.muted, agentName(shown), false)
            .prop('numberOfLines', 2)
            .style({ fontWeight: isHere ? '600' : '400' }),
          under === ''
            ? null
            : h.view
                .style({ flexDirection: 'row', alignItems: 'center', gap: 6, marginTop: 2 })
                .children(
                  mark === null ? null : RoleMarkView(h, palette, mark, shown.kind === 'open'),
                  h.text
                    .prop('numberOfLines', 1)
                    .style({ flexShrink: 1, fontSize: 13, color: palette.muted })
                    .children(under),
                ),
        ),
      h.text.key('state').style({ fontSize: 12, color: palette.muted }).children(agentState(shown)),
    )
}
