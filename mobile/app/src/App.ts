import {
  AccessibilityInfo,
  Css,
  Pressable,
  SafeArea,
  Stack,
  StackSlide,
  StackSwipe,
} from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as NativeRouter from '@effect/ui-native/NativeRouter'
import * as Component from '@effect/ui/Component'
import * as UiSchema from '@effect/ui/UiSchema'
import { Layer, Schema } from 'effect'
import { AgentSheet } from './AgentSheet'
import { AttachSheet } from './AttachSheet'
import { DiscardAttachment, PickAttachments, ReadUploadGallery, RemoveUpload } from './attachments'
import { Approvals } from './ApprovalsScreen'
import { Artifact, LoadArtifact, SendArtifactComments } from './ArtifactScreen'
import { AskCommand } from './AskCommandScreen'
import {
  ActOnCall,
  AnswerCall,
  CompactChat,
  ContinueChat,
  DismissFailure,
  ReadDiff,
  ReadRestored,
  ReadRules,
  RevokeRule,
  StopChat,
  TellChat,
} from './chat/ChatScreen'
import {
  AnswerCard,
  ActOnCard,
  FeedCard,
  FindSeeds,
  OpenUnlisted,
  RunCard,
  SendAgentMessage,
  TookPicture,
  ShowPicture,
  WantCardData,
} from './chat/Card'
import { LoadMessageImage, ReadMessageGallery } from './chat/MessageImages'
import { PickModel, ReadModels } from './chat/ModelSheet'
import { LoadPicture } from './chat/Pictures'
import { KeepChatDraft, RestChatDraft, SaveChatDraft } from './chatDrafts'
import { Ask, CopyText } from './AskScreen'
import { FileScreen, ReadFile, ShareFile, ShowFile } from './FileScreen'
import { Garden, GetSeed, MoveSeed, Seed, ToggleSeedTodo } from './GardenScreen'
import { AppMessage, isOwnerMessage } from './model'
import {
  AddNote,
  ClearPushBell,
  DismissAsk,
  SettleTurn,
  EndWait,
  FetchHarnessLogo,
  ForgetOldFiles,
  LoadImage,
  LoadPairings,
  LookUp,
  LookUpWords,
  AskTouchedWords,
  CopyReference,
  Owner,
  PairWithCode,
  ReconcilePush,
  RegisterPush,
  RevokePairing,
  RunSurfaceAction,
  KeepAfterSettling,
  SavePairings,
  ScanCode,
  SendAnswer,
  SendPrompt,
  SendWords,
  AskPlaceFiles,
  WriteSummary,
  SetPushBell,
  SetPushPrefs,
  EndAgent,
  FoldQueue,
  StartCrewMember,
  hideKeyboard,
} from './Owner'
import { KeepComment, ReadComments, SendComment } from './fileComments'
import { KeepReview, ReadPlan, SendReview } from './planReviews'
import { GoToMark, ReviewScreen } from './ReviewScreen'
import { DeleteBoard, RenameBoard } from './boardChanges'
import { FindNotes, ListNotebookFolder, Notebook, NotebookFolder } from './NotebookScreen'
import { paletteOf } from './Page'
import { Pairings } from './PairingsScreen'
import { Phone } from './Phone'
import { Queue } from './QueueScreen'
import { ListSessionFiles } from './sessionFiles'
import { ReferenceOverlay } from './ReferenceOverlay'
import { Board } from './BoardScreen'
import { BotDetails } from './BotDetailsScreen'
import { SessionFiles } from './SessionFilesScreen'
import { columnsIn, followKept, type Columns } from './columns'
import {
  AppRoute,
  ShowFrom,
  ShowRoot,
  isList,
  navigationOf,
  showRoot,
  type ListPlace,
  type TabRoot,
} from './routes'
import { lift, moveBetween } from './motion'
import { Notifications } from './NotificationsScreen'
import { RunTiming, Timing } from './TimingScreen'
import { SendKey, Session } from './SessionScreen'
import { SurfaceScreen } from './Surface'
import { readRendered, rendererPage, webView } from './WebView'
import { dark, light, type H, type Palette } from './ui'

const Tab = (h: H, palette: Palette, label: string, on: boolean, onPress: AppMessage) =>
  Pressable(h, { onPress })
    .prop('accessibilityRole', 'tab')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected: on })
    .style({ flex: 1, paddingVertical: 12, alignItems: 'center' })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .prop('adjustsFontSizeToFit', true)
        .prop('maxFontSizeMultiplier', 1.2)
        .style({ fontSize: 15, fontWeight: '600', color: on ? palette.accent : palette.muted })
        .children(label),
    )

// Past the tallest bottom inset: the 34 pt home indicator on a Face ID iPhone,
// 48 dp of Android's three-button navigation.
const bottomInsetReach = 200

const swipeEdge = 50

const TabBarSurfacePastBottomEdge = (h: H, palette: Palette) =>
  h.view.style({
    position: 'absolute',
    top: '100%',
    left: 0,
    right: 0,
    height: bottomInsetReach,
    backgroundColor: palette.surface,
  })

const TabBar = Native.component({
  name: 'TabBar',
  props: Schema.Struct({ tab: Schema.Literals(['Queue', 'Garden', 'Notebook', 'Pairings']) }),
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
    return go ? $.run(go) : $.model
  },
  view: (h) => {
    const { tab } = h.props
    const palette = paletteOf(h.reads.owner)
    return h.view
      .style({
        flexDirection: 'row',
        borderTopWidth: 1,
        borderTopColor: palette.line,
        backgroundColor: palette.surface,
      })
      .children(
        TabBarSurfacePastBottomEdge(h, palette),
        Tab(h, palette, 'Queue', tab === 'Queue', AppMessage.PressedQueueTab()),
        Tab(h, palette, 'Garden', tab === 'Garden', AppMessage.PressedGardenTab()),
        Tab(h, palette, 'Notebook', tab === 'Notebook', AppMessage.PressedNotebookTab()),
        Tab(h, palette, 'Pairings', tab === 'Pairings', AppMessage.PressedPairingsTab()),
      )
  },
})

const DiagramRenderers = Native.component({
  name: 'DiagramRenderers',
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => (isOwnerMessage(message) ? $.send(Owner, message) : $.model),
  view: (h) => {
    const { diagrams, dark } = h.reads.owner
    const loading = Object.entries(diagrams).filter(([, shown]) => shown.status === 'loading')
    return h.view
      .prop('pointerEvents', 'none')
      .style({ position: 'absolute', left: 0, right: 0, top: 0, height: 1, opacity: 0 })
      .children(
        ...loading.slice(0, 1).map(([code]) =>
          webView
            .key(code)
            .prop('testID', 'diagram-renderer')
            .prop('html', rendererPage(code, dark))
            .style({ width: '100%', height: 1 })
            .on('message', ({ data }: { readonly data: string }) => {
              const rendered = readRendered(data)
              return 'svg' in rendered
                ? AppMessage.RenderedDiagram({ code, ...rendered })
                : AppMessage.FailedDiagram({ code, message: rendered.error })
            }),
        ),
      )
  },
})

const RootMessage = UiSchema.TaggedEnum({
  Navigated: { navigation: NativeRouter.Navigation(AppRoute) },
  MeasuredWindow: { width: Schema.Finite },
  MeasuredTabs: { height: Schema.Finite },
  FinishedPlace: { top: Schema.NullOr(AppRoute) },
  LearnedReduceMotion: { reduced: Schema.Boolean },
})

type Entry = NativeRouter.Stack<AppRoute>[number]

const ScreenOf = (
  s: Native.H<never>,
  stack: NativeRouter.Stack<AppRoute>,
  beside: ReadonlyArray<AppRoute>,
  entry: Entry,
) => {
  const index = stack.findIndex((candidate) => candidate.id === entry.id)
  const under = stack[index - 1]?.route ?? null
  const place: ListPlace = { index: Math.max(0, index), beside }
  return AppRoute.match(entry.route, {
    Queue: () => Queue(s, { props: { place } }),
    Pairings: () => Pairings(s, { props: { place } }),
    Garden: () => Garden(s, { props: { place } }),
    Notebook: () => Notebook(s, { props: { place } }),
    NotebookFolder: ({ params, search }) => NotebookFolder(s, { props: { ...params, ...search, place } }),
    SessionFiles: ({ params }) => SessionFiles(s, { props: params }),
    BotDetails: ({ params, search }) => BotDetails(s, { props: { ...params, ...search } }),
    Board: ({ params, search }) => Board(s, { props: { ...params, ...search } }),
    Timing: () => Timing(s, {}),
    Ask: ({ params }) => Ask(s, { props: { ...params, place: 'page' } }),
    Seed: ({ params }) => Seed(s, { props: { ...params, under } }),
    Session: ({ params, search }) => Session(s, { props: { ...params, ...search } }),
    Surface: ({ params }) => SurfaceScreen(s, { props: params }),
    Notifications: ({ params }) => Notifications(s, { props: params }),
    Approvals: ({ params }) => Approvals(s, { props: params }),
    AskCommand: ({ params }) => AskCommand(s, { props: params }),
    Review: ({ params, search }) => ReviewScreen(s, { props: { ...params, ...search } }),
    File: ({ params, search }) => FileScreen(s, { props: { ...params, ...search } }),
    Artifact: ({ params, search }) =>
      Artifact(s, { props: { ...params, ...search, state: search.state ?? '' } }),
  })
}

const rootOf = (stack: NativeRouter.Stack<AppRoute>): TabRoot['_tag'] => {
  const root = stack[0]?.route._tag
  return root === 'Garden' || root === 'Notebook' || root === 'Pairings' ? root : 'Queue'
}

const topOf = (stack: NativeRouter.Stack<AppRoute>) => stack.at(-1)?.route._tag

const pageOf = (entry: { readonly id: number; readonly route: unknown }) => entry as Entry

const coversTabs = ({ _tag }: AppRoute) =>
  _tag === 'Session' ||
  _tag === 'BotDetails' ||
  _tag === 'Board' ||
  _tag === 'AskCommand' ||
  _tag === 'Artifact'

// The 34 pt home indicator and 2 pt to spare.
const liftedFoot = 36

/** What a page shows past its bottom edge: its own ground, and the edge that tells it from the next page as it lifts. */
const PageFoot = (h: Native.H<any>, palette: Palette, covers: boolean, lifts: boolean) =>
  h.view
    .key('foot')
    .prop('pointerEvents', 'none')
    .style({
      position: 'absolute',
      top: '100%',
      left: 0,
      right: 0,
      height: !covers ? 0 : lifts ? liftedFoot : bottomInsetReach,
      backgroundColor: palette.page,
    })
    .children(
      lifts
        ? h.view.style({
            position: 'absolute',
            top: '100%',
            left: 0,
            right: 0,
            height: 1,
            backgroundColor: palette.line,
            boxShadow: [{ offsetX: 0, offsetY: 4, blurRadius: 24, color: Css.color('rgba(0, 0, 0, 0.3)') }],
          })
        : null,
    )

/** Cuts the pages off at the status bar, and not at the bottom edge of the screen, which they reach past. */
const PagesWindow = (h: Native.H<any>, pages: Native.ViewElement<any, any, Native.ViewEvents, 'view'>) =>
  h.view
    .key('pages')
    .prop('pointerEvents', 'box-none')
    .style({
      position: 'absolute',
      top: 0,
      left: 0,
      right: 0,
      bottom: -bottomInsetReach,
      overflow: 'hidden',
    })
    .children(
      h.view
        .prop('pointerEvents', 'box-none')
        .style({ flex: 1, marginBottom: bottomInsetReach })
        .children(pages),
    )

const listsIn = (stack: NativeRouter.Stack<AppRoute>) => {
  const first = stack.findIndex(({ route }) => !isList(route))
  return first < 0 ? stack.length : first
}

const NothingOpen = (h: Native.H<any>, palette: Palette, { list }: Columns) =>
  h.view
    .key('nothing-open')
    .prop('testID', 'nothing-open')
    .style({
      position: 'absolute',
      top: 0,
      bottom: 0,
      left: list,
      right: 0,
      alignItems: 'center',
      justifyContent: 'center',
      padding: 24,
    })
    .children(
      h.text
        .style({ fontSize: 15, color: palette.muted, textAlign: 'center' })
        .children('Pick something in the list to open it here.'),
    )

const Divider = (h: Native.H<any>, palette: Palette, { list }: Columns) =>
  h.view
    .key('divider')
    .prop('pointerEvents', 'none')
    .style({
      position: 'absolute',
      top: 0,
      bottom: -bottomInsetReach,
      left: list - 1,
      width: 1,
      backgroundColor: palette.line,
    })

export const AppNoDeps = Native.component({
  name: 'App',
  props: Schema.Struct({ stack: NativeRouter.Stack(AppRoute) }),
  model: Schema.Struct({
    stack: NativeRouter.Stack(AppRoute),
    left: NativeRouter.Stack(AppRoute),
    width: Schema.Finite,
    tabs: Schema.Finite,
    /** The top page when the user finished with an agent. */
    finished: Schema.Int,
    reduced: Schema.Boolean,
  }),
  message: RootMessage,
}).make({
  init: ($) => ({ stack: $.props.stack, left: [], width: 0, tabs: 0, finished: -1, reduced: false }),
  update: {
    Navigated: ($, { navigation }) => {
      const { model } = $
      const { stack, left } = followKept(model, navigation, columnsIn(model.width) !== null)
      const topChanged = model.stack.at(-1)?.id !== stack.at(-1)?.id
      const next = $.evolve({ stack: () => stack, left: () => left })
      return topChanged ? next.run(hideKeyboard) : next
    },
    MeasuredWindow: ($, { width }) => $.evolve({ width: () => width }),
    MeasuredTabs: ($, { height }) => $.evolve({ tabs: () => height }),
    FinishedPlace: ($, { top }) =>
      $.evolve({ finished: () => $.model.stack.at(-1)!.id }).run(showRoot(AppRoute.Queue(), top)),
    LearnedReduceMotion: ($, { reduced }) => $.evolve({ reduced: () => reduced }),
  },
  subscriptions: ({ model }) => [
    NativeRouter.subscription(AppRoute, model.stack, (navigation) => RootMessage.Navigated({ navigation })),
    AccessibilityInfo.onChange('reduceMotion', (reduced) => RootMessage.LearnedReduceMotion({ reduced })),
  ],
  view: (h, { stack, width, tabs, finished, reduced }) =>
    Owner(h, {
      onEmit: { FinishedPlace: ({ top }) => RootMessage.FinishedPlace({ top }) },
      view: ({ homes, dark: isDark, attachOpen, agentSheetOpen, menuOpen }) => {
        const palette = isDark ? dark : light
        const top = topOf(stack)
        const columns = top === 'Board' ? null : columnsIn(width)
        const lists = listsIn(stack)
        const beside = columns === null ? [] : stack.slice(lists).map(({ route }) => route)
        const tabsCovered = columns === null && coversTabs(stack.at(-1)!.route)
        const moves = moveBetween(homes, finished, reduced)
        const tabBar = h.view
          .key('tabs')
          .prop('accessibilityElementsHidden', tabsCovered)
          .prop('importantForAccessibility', tabsCovered ? 'no-hide-descendants' : 'auto')
          .style({
            position: 'absolute',
            left: 0,
            bottom: 0,
            ...(columns === null ? { right: 0 } : { width: columns.list - 1 }),
          })
          .on('layout', ({ layout }) => RootMessage.MeasuredTabs({ height: layout.height }))
          .children(TabBar(h, { props: { tab: rootOf(stack) } }))
        return SafeArea(h)
          .style({ flex: 1, backgroundColor: palette.page })
          .children(
            h.view
              .prop('testID', 'window')
              .prop('collapsable', false)
              .prop('importantForAccessibility', menuOpen ? 'no-hide-descendants' : 'auto')
              .style({ flex: 1 })
              .on('layout', ({ layout }) => RootMessage.MeasuredWindow({ width: layout.width }))
              .children(
                h.view
                  .key('under-sheet')
                  .prop('testID', 'under-sheet')
                  .prop('collapsable', false)
                  .prop(
                    'importantForAccessibility',
                    agentSheetOpen || attachOpen ? 'no-hide-descendants' : 'auto',
                  )
                  .style({ flex: 1 })
                  .children(
                    columns === null || beside.length > 0 ? null : NothingOpen(h, palette, columns),
                    columns === null ? tabBar : null,
                    PagesWindow(
                      h,
                      Stack(h, {
                        entries: stack,
                        screen: (s, entry) => ScreenOf(s, stack, beside, entry),
                        transition: StackSlide.slide({
                          swipeBack: StackSwipe.swipeBack({
                            edge: top === 'Board' ? 0 : swipeEdge + (columns?.list ?? 0),
                          }),
                          ...(columns === null
                            ? {
                                pages: {
                                  bottom: (page) => (coversTabs(pageOf(page).route) ? 0 : tabs),
                                  move: (left, next) => moves(pageOf(left), pageOf(next)),
                                  below: (under, page, move) =>
                                    PageFoot(under, palette, coversTabs(pageOf(page).route), move === lift),
                                },
                              }
                            : { beside: { count: lists, width: columns.list, bottom: tabs } }),
                        }),
                      }).key(rootOf(stack)),
                    ),
                    columns === null ? null : Divider(h, palette, columns),
                    columns === null ? null : tabBar,
                    DiagramRenderers(h, { key: 'diagrams' }),
                  ),
                agentSheetOpen ? AgentSheet(h, { key: 'agent-sheet' }) : null,
                attachOpen ? AttachSheet(h, { key: 'attach-sheet', props: { dark: isDark } }) : null,
              ),
            ReferenceOverlay(h, { key: 'reference', props: { menuOpen } }),
          )
      },
    }),
})

export const appLayers = Layer.mergeAll(
  ShowRoot.layer,
  ShowFrom.layer,
  LoadPairings.layer,
  SavePairings.layer,
  KeepAfterSettling.layer,
  ForgetOldFiles.layer,
  ScanCode.layer,
  PairWithCode.layer,
  StartCrewMember.layer,
  RevokePairing.layer,
  SetPushBell.layer,
  ClearPushBell.layer,
  SetPushPrefs.layer,
  ReconcilePush.layer,
  RegisterPush.layer,
  SendPrompt.layer,
  SendWords.layer,
  AskPlaceFiles.layer,
  WriteSummary.layer,
  KeepChatDraft.layer,
  RestChatDraft.layer,
  SaveChatDraft.layer,
  SendKey.layer,
  TellChat.layer,
  ContinueChat.layer,
  DismissFailure.layer,
  CompactChat.layer,
  ReadModels.layer,
  PickModel.layer,
  ReadDiff.layer,
  ReadRestored.layer,
  StopChat.layer,
  ActOnCall.layer,
  AnswerCall.layer,
  ReadRules.layer,
  RevokeRule.layer,
  SendAnswer.layer,
  DismissAsk.layer,
  SettleTurn.layer,
  EndAgent.layer,
  FoldQueue.layer,
  LoadImage.layer,
  RunSurfaceAction.layer,
  RunCard.layer,
  SendAgentMessage.layer,
  TookPicture.layer,
  ShowPicture.layer,
  FindSeeds.layer,
  OpenUnlisted.layer,
  AnswerCard.layer,
  ActOnCard.layer,
  FeedCard.layer,
  WantCardData.layer,
  LoadPicture.layer,
  LoadMessageImage.layer,
  ReadMessageGallery.layer,
  PickAttachments.layer,
  DiscardAttachment.layer,
  RemoveUpload.layer,
  ReadUploadGallery.layer,
  LoadArtifact.layer,
  ListNotebookFolder.layer,
  FindNotes.layer,
  RenameBoard.layer,
  DeleteBoard.layer,
  ListSessionFiles.layer,
  SendComment.layer,
  KeepComment.layer,
  ReadComments.layer,
  SendReview.layer,
  KeepReview.layer,
  ReadPlan.layer,
  GoToMark.layer,
  ReadFile.layer,
  ShowFile.layer,
  ShareFile.layer,
  SendArtifactComments.layer,
  CopyText.layer,
  GetSeed.layer,
  AddNote.layer,
  MoveSeed.layer,
  ToggleSeedTodo.layer,
  EndWait.layer,
  FetchHarnessLogo.layer,
  LookUp.layer,
  LookUpWords.layer,
  AskTouchedWords.layer,
  CopyReference.layer,
  RunTiming.layer,
)

export const App = AppNoDeps.pipe(Component.provide(appLayers.pipe(Layer.provideMerge(Phone.layer))))
