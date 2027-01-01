// To parse this data:
//
//   import { Convert, HomeGatewayActionOutcome, HomeGatewayApprovalRule, HomeGatewayApprovalRuleRevoke, HomeGatewayApprovalRuleScope, HomeGatewayApprovalRules, HomeGatewayArtifactBox, HomeGatewayArtifactChanged, HomeGatewayArtifactChunk, HomeGatewayArtifactClose, HomeGatewayArtifactComment, HomeGatewayArtifactCommentCommand, HomeGatewayArtifactCommentResult, HomeGatewayArtifactError, HomeGatewayArtifactGet, HomeGatewayArtifactOpen, HomeGatewayArtifactWindow, HomeGatewayAsk, HomeGatewayAskAnswer, HomeGatewayAskAnswerArtifact, HomeGatewayAskAnswerCommand, HomeGatewayAskAnswerResult, HomeGatewayAskChoice, HomeGatewayAskCommandBlock, HomeGatewayAskCommandOpen, HomeGatewayAskCommandOpenResult, HomeGatewayAskCommandRun, HomeGatewayAskCommandRunState, HomeGatewayAskDefault, HomeGatewayAskDismissCommand, HomeGatewayAskDismissResult, HomeGatewayAskEvent, HomeGatewayAskFile, HomeGatewayAskImage, HomeGatewayAskImageChunk, HomeGatewayAskImageError, HomeGatewayAskNumberSpec, HomeGatewayAskPart, HomeGatewayAskPlace, HomeGatewayAskQuestion, HomeGatewayAskQuestionKind, HomeGatewayAskReply, HomeGatewayAskSeedMentions, HomeGatewayAskSeedMentionsResult, HomeGatewayAskThread, HomeGatewayAskWhen, HomeGatewayAskWhenOp, HomeGatewayAsks, HomeGatewayAttachmentDiscard, HomeGatewayAttachmentDiscardResult, HomeGatewayAttachmentOwner, HomeGatewayAttachmentOwnerKind, HomeGatewayAttachmentPut, HomeGatewayAttachmentPutResult, HomeGatewayAttnData, HomeGatewayCardConfirm, HomeGatewayCardOpens, HomeGatewayCardScreen, HomeGatewayCardSource, HomeGatewayCardUnwatch, HomeGatewayCardWatch, HomeGatewayChatAgent, HomeGatewayChatAgentStatus, HomeGatewayChatApprovalChoice, HomeGatewayChatApprove, HomeGatewayChatApproveResult, HomeGatewayChatBackground, HomeGatewayChatBringBack, HomeGatewayChatCallStop, HomeGatewayChatContinue, HomeGatewayChatDismissFailure, HomeGatewayChatDismissTarget, HomeGatewayChatDraft, HomeGatewayChatDraftChanged, HomeGatewayChatDraftPicture, HomeGatewayChatDraftSave, HomeGatewayChatDraftSaveResult, HomeGatewayChatDrafts, HomeGatewayChatFailure, HomeGatewayChatFailureKind, HomeGatewayChatFailureStep, HomeGatewayChatFileBring, HomeGatewayChatFileBringResult, HomeGatewayChatFileDiff, HomeGatewayChatModel, HomeGatewayChatModels, HomeGatewayChatModelsResult, HomeGatewayChatNote, HomeGatewayChatPicture, HomeGatewayChatPictureChunk, HomeGatewayChatPictureError, HomeGatewayChatPointFiles, HomeGatewayChatResult, HomeGatewayChatRows, HomeGatewayChatRowsResult, HomeGatewayChatStop, HomeGatewayChatStopTarget, HomeGatewayChatTree, HomeGatewayChatWatch, HomeGatewayCheckState, HomeGatewayCheckTally, HomeGatewayClosedDispatcher, HomeGatewayClosedLogo, HomeGatewayClosedWorker, HomeGatewayCourierACK, HomeGatewayCourierClose, HomeGatewayCourierEnded, HomeGatewayCrewMemberBetweenSessions, HomeGatewayCrewStart, HomeGatewayCrewStartResult, HomeGatewayDataChange, HomeGatewayDelegationRole, HomeGatewayFileChunk, HomeGatewayFileClose, HomeGatewayFileCommentCommand, HomeGatewayFileCommentMessage, HomeGatewayFileCommentResult, HomeGatewayFileCommentThread, HomeGatewayFileComments, HomeGatewayFileCommentsResult, HomeGatewayFileError, HomeGatewayFileKind, HomeGatewayFileOpen, HomeGatewayFileOpened, HomeGatewayFileShownBy, HomeGatewayFoundSeed, HomeGatewayGarden, HomeGatewayGardenSearch, HomeGatewayGardenSearchResult, HomeGatewayGardenSeeds, HomeGatewayHarnessLogo, HomeGatewayHarnessLogoResult, HomeGatewayHello, HomeGatewayLaunch, HomeGatewayModel, HomeGatewayModelGroup, HomeGatewayModule, HomeGatewayModuleChanged, HomeGatewayModuleDataIn, HomeGatewayModuleLocalData, HomeGatewayModuleResult, HomeGatewayModuleRun, HomeGatewayModuleScreen, HomeGatewayModuleSources, HomeGatewayModuleWrite, HomeGatewayNeedsYou, HomeGatewayNotebookEntry, HomeGatewayNotebookFolder, HomeGatewayNotebookNotes, HomeGatewayNotebookResult, HomeGatewayPairingRevoke, HomeGatewayPairingRevokeResult, HomeGatewayPing, HomeGatewayPlan, HomeGatewayPlanGet, HomeGatewayPlanMark, HomeGatewayPlanMarkKind, HomeGatewayPlanRead, HomeGatewayPlanReview, HomeGatewayPlanReviewChanged, HomeGatewayPlanReviewSend, HomeGatewayPlanReviewSendResult, HomeGatewayPlotProgress, HomeGatewayPointFiles, HomeGatewayPong, HomeGatewayProfile, HomeGatewayPushBell, HomeGatewayPushBellClear, HomeGatewayPushBellClearResult, HomeGatewayPushBellScope, HomeGatewayPushBellSet, HomeGatewayPushBellSetResult, HomeGatewayPushKey, HomeGatewayPushLevel, HomeGatewayPushNotify, HomeGatewayPushPrefs, HomeGatewayPushPrefsEvent, HomeGatewayPushPrefsSet, HomeGatewayPushPrefsSetResult, HomeGatewayPushRules, HomeGatewayQueueFoldSet, HomeGatewayQueueFoldSetResult, HomeGatewayQueueOrder, HomeGatewayQueuePlace, HomeGatewayRefused, HomeGatewayResolvedRef, HomeGatewayResolvedSlug, HomeGatewaySeed, HomeGatewaySeedBlockToggle, HomeGatewaySeedBodyChunk, HomeGatewaySeedBodyFormat, HomeGatewaySeedBodyGet, HomeGatewaySeedBodyMismatch, HomeGatewaySeedChanged, HomeGatewaySeedCheck, HomeGatewaySeedDetail, HomeGatewaySeedError, HomeGatewaySeedGet, HomeGatewaySeedLogEntry, HomeGatewaySeedLookup, HomeGatewaySeedLookupResult, HomeGatewaySeedMention, HomeGatewaySeedMove, HomeGatewaySeedNoteCommand, HomeGatewaySeedResult, HomeGatewaySeedStatus, HomeGatewaySeedVerb, HomeGatewaySeedWait, HomeGatewaySeedWaitAction, HomeGatewaySeedWaitEndCommand, HomeGatewaySentPlanMark, HomeGatewaySession, HomeGatewaySessionClose, HomeGatewaySessionCloseResult, HomeGatewaySessionFile, HomeGatewaySessionFileUse, HomeGatewaySessionFiles, HomeGatewaySessionFilesResult, HomeGatewaySessionKind, HomeGatewaySessionReopen, HomeGatewaySessionReopenResult, HomeGatewaySessionSettle, HomeGatewaySessionSettleResult, HomeGatewaySessionState, HomeGatewaySessions, HomeGatewaySessionsClosed, HomeGatewaySessionsClosedResult, HomeGatewayShareDiscard, HomeGatewayShareDiscardResult, HomeGatewayShareFile, HomeGatewayShareFileResult, HomeGatewayShareSend, HomeGatewayShareSendResult, HomeGatewaySurfaceAction, HomeGatewaySurfaceActionResult, HomeGatewaySurfaceChanged, HomeGatewaySurfaceClose, HomeGatewaySurfaceOpen, HomeGatewayUnserved, HomeGatewayWaitCondition, HomeGatewayWaitConditionKind, HomeGatewayWaitEnd, HomeGatewayWaitEndCause, HomeGatewayWaitWakes, HomeGatewayWakeCheck, HomeGatewayWakeCheckState, HomeGatewayWelcome, SubmitPrompt, SubmitResult, TerminalAttach, TerminalCredit, TerminalDetach, TerminalEnded, TerminalError, TerminalFocus, TerminalInput, TerminalResize, TerminalResized, TerminalScreen } from "./generated";
//
//   const homeGatewayActionOutcome = Convert.toHomeGatewayActionOutcome(json);
//   const homeGatewayApprovalRule = Convert.toHomeGatewayApprovalRule(json);
//   const homeGatewayApprovalRuleRevoke = Convert.toHomeGatewayApprovalRuleRevoke(json);
//   const homeGatewayApprovalRuleScope = Convert.toHomeGatewayApprovalRuleScope(json);
//   const homeGatewayApprovalRules = Convert.toHomeGatewayApprovalRules(json);
//   const homeGatewayArtifactBox = Convert.toHomeGatewayArtifactBox(json);
//   const homeGatewayArtifactChanged = Convert.toHomeGatewayArtifactChanged(json);
//   const homeGatewayArtifactChunk = Convert.toHomeGatewayArtifactChunk(json);
//   const homeGatewayArtifactClose = Convert.toHomeGatewayArtifactClose(json);
//   const homeGatewayArtifactComment = Convert.toHomeGatewayArtifactComment(json);
//   const homeGatewayArtifactCommentCommand = Convert.toHomeGatewayArtifactCommentCommand(json);
//   const homeGatewayArtifactCommentResult = Convert.toHomeGatewayArtifactCommentResult(json);
//   const homeGatewayArtifactError = Convert.toHomeGatewayArtifactError(json);
//   const homeGatewayArtifactGet = Convert.toHomeGatewayArtifactGet(json);
//   const homeGatewayArtifactOpen = Convert.toHomeGatewayArtifactOpen(json);
//   const homeGatewayArtifactWindow = Convert.toHomeGatewayArtifactWindow(json);
//   const homeGatewayAsk = Convert.toHomeGatewayAsk(json);
//   const homeGatewayAskAnswer = Convert.toHomeGatewayAskAnswer(json);
//   const homeGatewayAskAnswerArtifact = Convert.toHomeGatewayAskAnswerArtifact(json);
//   const homeGatewayAskAnswerCommand = Convert.toHomeGatewayAskAnswerCommand(json);
//   const homeGatewayAskAnswerResult = Convert.toHomeGatewayAskAnswerResult(json);
//   const homeGatewayAskChoice = Convert.toHomeGatewayAskChoice(json);
//   const homeGatewayAskCommandBlock = Convert.toHomeGatewayAskCommandBlock(json);
//   const homeGatewayAskCommandOpen = Convert.toHomeGatewayAskCommandOpen(json);
//   const homeGatewayAskCommandOpenResult = Convert.toHomeGatewayAskCommandOpenResult(json);
//   const homeGatewayAskCommandRun = Convert.toHomeGatewayAskCommandRun(json);
//   const homeGatewayAskCommandRunState = Convert.toHomeGatewayAskCommandRunState(json);
//   const homeGatewayAskDefault = Convert.toHomeGatewayAskDefault(json);
//   const homeGatewayAskDismissCommand = Convert.toHomeGatewayAskDismissCommand(json);
//   const homeGatewayAskDismissResult = Convert.toHomeGatewayAskDismissResult(json);
//   const homeGatewayAskEvent = Convert.toHomeGatewayAskEvent(json);
//   const homeGatewayAskFile = Convert.toHomeGatewayAskFile(json);
//   const homeGatewayAskImage = Convert.toHomeGatewayAskImage(json);
//   const homeGatewayAskImageChunk = Convert.toHomeGatewayAskImageChunk(json);
//   const homeGatewayAskImageError = Convert.toHomeGatewayAskImageError(json);
//   const homeGatewayAskNumberSpec = Convert.toHomeGatewayAskNumberSpec(json);
//   const homeGatewayAskPart = Convert.toHomeGatewayAskPart(json);
//   const homeGatewayAskPlace = Convert.toHomeGatewayAskPlace(json);
//   const homeGatewayAskQuestion = Convert.toHomeGatewayAskQuestion(json);
//   const homeGatewayAskQuestionKind = Convert.toHomeGatewayAskQuestionKind(json);
//   const homeGatewayAskReply = Convert.toHomeGatewayAskReply(json);
//   const homeGatewayAskSeedMentions = Convert.toHomeGatewayAskSeedMentions(json);
//   const homeGatewayAskSeedMentionsResult = Convert.toHomeGatewayAskSeedMentionsResult(json);
//   const homeGatewayAskThread = Convert.toHomeGatewayAskThread(json);
//   const homeGatewayAskWhen = Convert.toHomeGatewayAskWhen(json);
//   const homeGatewayAskWhenOp = Convert.toHomeGatewayAskWhenOp(json);
//   const homeGatewayAsks = Convert.toHomeGatewayAsks(json);
//   const homeGatewayAttachmentDiscard = Convert.toHomeGatewayAttachmentDiscard(json);
//   const homeGatewayAttachmentDiscardResult = Convert.toHomeGatewayAttachmentDiscardResult(json);
//   const homeGatewayAttachmentOwner = Convert.toHomeGatewayAttachmentOwner(json);
//   const homeGatewayAttachmentOwnerKind = Convert.toHomeGatewayAttachmentOwnerKind(json);
//   const homeGatewayAttachmentPut = Convert.toHomeGatewayAttachmentPut(json);
//   const homeGatewayAttachmentPutResult = Convert.toHomeGatewayAttachmentPutResult(json);
//   const homeGatewayAttnData = Convert.toHomeGatewayAttnData(json);
//   const homeGatewayCardConfirm = Convert.toHomeGatewayCardConfirm(json);
//   const homeGatewayCardOpens = Convert.toHomeGatewayCardOpens(json);
//   const homeGatewayCardScreen = Convert.toHomeGatewayCardScreen(json);
//   const homeGatewayCardSource = Convert.toHomeGatewayCardSource(json);
//   const homeGatewayCardUnwatch = Convert.toHomeGatewayCardUnwatch(json);
//   const homeGatewayCardWatch = Convert.toHomeGatewayCardWatch(json);
//   const homeGatewayChatAgent = Convert.toHomeGatewayChatAgent(json);
//   const homeGatewayChatAgentStatus = Convert.toHomeGatewayChatAgentStatus(json);
//   const homeGatewayChatApprovalChoice = Convert.toHomeGatewayChatApprovalChoice(json);
//   const homeGatewayChatApprove = Convert.toHomeGatewayChatApprove(json);
//   const homeGatewayChatApproveResult = Convert.toHomeGatewayChatApproveResult(json);
//   const homeGatewayChatBackground = Convert.toHomeGatewayChatBackground(json);
//   const homeGatewayChatBringBack = Convert.toHomeGatewayChatBringBack(json);
//   const homeGatewayChatCallStop = Convert.toHomeGatewayChatCallStop(json);
//   const homeGatewayChatContinue = Convert.toHomeGatewayChatContinue(json);
//   const homeGatewayChatDismissFailure = Convert.toHomeGatewayChatDismissFailure(json);
//   const homeGatewayChatDismissTarget = Convert.toHomeGatewayChatDismissTarget(json);
//   const homeGatewayChatDraft = Convert.toHomeGatewayChatDraft(json);
//   const homeGatewayChatDraftChanged = Convert.toHomeGatewayChatDraftChanged(json);
//   const homeGatewayChatDraftPicture = Convert.toHomeGatewayChatDraftPicture(json);
//   const homeGatewayChatDraftSave = Convert.toHomeGatewayChatDraftSave(json);
//   const homeGatewayChatDraftSaveResult = Convert.toHomeGatewayChatDraftSaveResult(json);
//   const homeGatewayChatDrafts = Convert.toHomeGatewayChatDrafts(json);
//   const homeGatewayChatFailure = Convert.toHomeGatewayChatFailure(json);
//   const homeGatewayChatFailureKind = Convert.toHomeGatewayChatFailureKind(json);
//   const homeGatewayChatFailureStep = Convert.toHomeGatewayChatFailureStep(json);
//   const homeGatewayChatFileBring = Convert.toHomeGatewayChatFileBring(json);
//   const homeGatewayChatFileBringResult = Convert.toHomeGatewayChatFileBringResult(json);
//   const homeGatewayChatFileDiff = Convert.toHomeGatewayChatFileDiff(json);
//   const homeGatewayChatModel = Convert.toHomeGatewayChatModel(json);
//   const homeGatewayChatModels = Convert.toHomeGatewayChatModels(json);
//   const homeGatewayChatModelsResult = Convert.toHomeGatewayChatModelsResult(json);
//   const homeGatewayChatNote = Convert.toHomeGatewayChatNote(json);
//   const homeGatewayChatPicture = Convert.toHomeGatewayChatPicture(json);
//   const homeGatewayChatPictureChunk = Convert.toHomeGatewayChatPictureChunk(json);
//   const homeGatewayChatPictureError = Convert.toHomeGatewayChatPictureError(json);
//   const homeGatewayChatPointFiles = Convert.toHomeGatewayChatPointFiles(json);
//   const homeGatewayChatResult = Convert.toHomeGatewayChatResult(json);
//   const homeGatewayChatRows = Convert.toHomeGatewayChatRows(json);
//   const homeGatewayChatRowsResult = Convert.toHomeGatewayChatRowsResult(json);
//   const homeGatewayChatStop = Convert.toHomeGatewayChatStop(json);
//   const homeGatewayChatStopTarget = Convert.toHomeGatewayChatStopTarget(json);
//   const homeGatewayChatTree = Convert.toHomeGatewayChatTree(json);
//   const homeGatewayChatWatch = Convert.toHomeGatewayChatWatch(json);
//   const homeGatewayCheckState = Convert.toHomeGatewayCheckState(json);
//   const homeGatewayCheckTally = Convert.toHomeGatewayCheckTally(json);
//   const homeGatewayClosedDispatcher = Convert.toHomeGatewayClosedDispatcher(json);
//   const homeGatewayClosedLogo = Convert.toHomeGatewayClosedLogo(json);
//   const homeGatewayClosedWorker = Convert.toHomeGatewayClosedWorker(json);
//   const homeGatewayCourierACK = Convert.toHomeGatewayCourierACK(json);
//   const homeGatewayCourierClose = Convert.toHomeGatewayCourierClose(json);
//   const homeGatewayCourierEnded = Convert.toHomeGatewayCourierEnded(json);
//   const homeGatewayCrewMemberBetweenSessions = Convert.toHomeGatewayCrewMemberBetweenSessions(json);
//   const homeGatewayCrewStart = Convert.toHomeGatewayCrewStart(json);
//   const homeGatewayCrewStartResult = Convert.toHomeGatewayCrewStartResult(json);
//   const homeGatewayDataChange = Convert.toHomeGatewayDataChange(json);
//   const homeGatewayDelegationRole = Convert.toHomeGatewayDelegationRole(json);
//   const homeGatewayFileChunk = Convert.toHomeGatewayFileChunk(json);
//   const homeGatewayFileClose = Convert.toHomeGatewayFileClose(json);
//   const homeGatewayFileCommentCommand = Convert.toHomeGatewayFileCommentCommand(json);
//   const homeGatewayFileCommentMessage = Convert.toHomeGatewayFileCommentMessage(json);
//   const homeGatewayFileCommentResult = Convert.toHomeGatewayFileCommentResult(json);
//   const homeGatewayFileCommentThread = Convert.toHomeGatewayFileCommentThread(json);
//   const homeGatewayFileComments = Convert.toHomeGatewayFileComments(json);
//   const homeGatewayFileCommentsResult = Convert.toHomeGatewayFileCommentsResult(json);
//   const homeGatewayFileError = Convert.toHomeGatewayFileError(json);
//   const homeGatewayFileKind = Convert.toHomeGatewayFileKind(json);
//   const homeGatewayFileOpen = Convert.toHomeGatewayFileOpen(json);
//   const homeGatewayFileOpened = Convert.toHomeGatewayFileOpened(json);
//   const homeGatewayFileShownBy = Convert.toHomeGatewayFileShownBy(json);
//   const homeGatewayFoundSeed = Convert.toHomeGatewayFoundSeed(json);
//   const homeGatewayGarden = Convert.toHomeGatewayGarden(json);
//   const homeGatewayGardenSearch = Convert.toHomeGatewayGardenSearch(json);
//   const homeGatewayGardenSearchResult = Convert.toHomeGatewayGardenSearchResult(json);
//   const homeGatewayGardenSeeds = Convert.toHomeGatewayGardenSeeds(json);
//   const homeGatewayHarnessLogo = Convert.toHomeGatewayHarnessLogo(json);
//   const homeGatewayHarnessLogoResult = Convert.toHomeGatewayHarnessLogoResult(json);
//   const homeGatewayHello = Convert.toHomeGatewayHello(json);
//   const homeGatewayLaunch = Convert.toHomeGatewayLaunch(json);
//   const homeGatewayModel = Convert.toHomeGatewayModel(json);
//   const homeGatewayModelGroup = Convert.toHomeGatewayModelGroup(json);
//   const homeGatewayModule = Convert.toHomeGatewayModule(json);
//   const homeGatewayModuleChanged = Convert.toHomeGatewayModuleChanged(json);
//   const homeGatewayModuleDataIn = Convert.toHomeGatewayModuleDataIn(json);
//   const homeGatewayModuleLocalData = Convert.toHomeGatewayModuleLocalData(json);
//   const homeGatewayModuleResult = Convert.toHomeGatewayModuleResult(json);
//   const homeGatewayModuleRun = Convert.toHomeGatewayModuleRun(json);
//   const homeGatewayModuleScreen = Convert.toHomeGatewayModuleScreen(json);
//   const homeGatewayModuleSources = Convert.toHomeGatewayModuleSources(json);
//   const homeGatewayModuleWrite = Convert.toHomeGatewayModuleWrite(json);
//   const homeGatewayNeedsYou = Convert.toHomeGatewayNeedsYou(json);
//   const homeGatewayNotebookEntry = Convert.toHomeGatewayNotebookEntry(json);
//   const homeGatewayNotebookFolder = Convert.toHomeGatewayNotebookFolder(json);
//   const homeGatewayNotebookNotes = Convert.toHomeGatewayNotebookNotes(json);
//   const homeGatewayNotebookResult = Convert.toHomeGatewayNotebookResult(json);
//   const homeGatewayPairingRevoke = Convert.toHomeGatewayPairingRevoke(json);
//   const homeGatewayPairingRevokeResult = Convert.toHomeGatewayPairingRevokeResult(json);
//   const homeGatewayPing = Convert.toHomeGatewayPing(json);
//   const homeGatewayPlan = Convert.toHomeGatewayPlan(json);
//   const homeGatewayPlanGet = Convert.toHomeGatewayPlanGet(json);
//   const homeGatewayPlanMark = Convert.toHomeGatewayPlanMark(json);
//   const homeGatewayPlanMarkKind = Convert.toHomeGatewayPlanMarkKind(json);
//   const homeGatewayPlanRead = Convert.toHomeGatewayPlanRead(json);
//   const homeGatewayPlanReview = Convert.toHomeGatewayPlanReview(json);
//   const homeGatewayPlanReviewChanged = Convert.toHomeGatewayPlanReviewChanged(json);
//   const homeGatewayPlanReviewSend = Convert.toHomeGatewayPlanReviewSend(json);
//   const homeGatewayPlanReviewSendResult = Convert.toHomeGatewayPlanReviewSendResult(json);
//   const homeGatewayPlotProgress = Convert.toHomeGatewayPlotProgress(json);
//   const homeGatewayPointFiles = Convert.toHomeGatewayPointFiles(json);
//   const homeGatewayPong = Convert.toHomeGatewayPong(json);
//   const homeGatewayProfile = Convert.toHomeGatewayProfile(json);
//   const homeGatewayPushBell = Convert.toHomeGatewayPushBell(json);
//   const homeGatewayPushBellClear = Convert.toHomeGatewayPushBellClear(json);
//   const homeGatewayPushBellClearResult = Convert.toHomeGatewayPushBellClearResult(json);
//   const homeGatewayPushBellScope = Convert.toHomeGatewayPushBellScope(json);
//   const homeGatewayPushBellSet = Convert.toHomeGatewayPushBellSet(json);
//   const homeGatewayPushBellSetResult = Convert.toHomeGatewayPushBellSetResult(json);
//   const homeGatewayPushKey = Convert.toHomeGatewayPushKey(json);
//   const homeGatewayPushLevel = Convert.toHomeGatewayPushLevel(json);
//   const homeGatewayPushNotify = Convert.toHomeGatewayPushNotify(json);
//   const homeGatewayPushPrefs = Convert.toHomeGatewayPushPrefs(json);
//   const homeGatewayPushPrefsEvent = Convert.toHomeGatewayPushPrefsEvent(json);
//   const homeGatewayPushPrefsSet = Convert.toHomeGatewayPushPrefsSet(json);
//   const homeGatewayPushPrefsSetResult = Convert.toHomeGatewayPushPrefsSetResult(json);
//   const homeGatewayPushRules = Convert.toHomeGatewayPushRules(json);
//   const homeGatewayQueueFoldSet = Convert.toHomeGatewayQueueFoldSet(json);
//   const homeGatewayQueueFoldSetResult = Convert.toHomeGatewayQueueFoldSetResult(json);
//   const homeGatewayQueueOrder = Convert.toHomeGatewayQueueOrder(json);
//   const homeGatewayQueuePlace = Convert.toHomeGatewayQueuePlace(json);
//   const homeGatewayRefused = Convert.toHomeGatewayRefused(json);
//   const homeGatewayResolvedRef = Convert.toHomeGatewayResolvedRef(json);
//   const homeGatewayResolvedSlug = Convert.toHomeGatewayResolvedSlug(json);
//   const homeGatewaySeed = Convert.toHomeGatewaySeed(json);
//   const homeGatewaySeedBlockToggle = Convert.toHomeGatewaySeedBlockToggle(json);
//   const homeGatewaySeedBodyChunk = Convert.toHomeGatewaySeedBodyChunk(json);
//   const homeGatewaySeedBodyFormat = Convert.toHomeGatewaySeedBodyFormat(json);
//   const homeGatewaySeedBodyGet = Convert.toHomeGatewaySeedBodyGet(json);
//   const homeGatewaySeedBodyMismatch = Convert.toHomeGatewaySeedBodyMismatch(json);
//   const homeGatewaySeedChanged = Convert.toHomeGatewaySeedChanged(json);
//   const homeGatewaySeedCheck = Convert.toHomeGatewaySeedCheck(json);
//   const homeGatewaySeedDetail = Convert.toHomeGatewaySeedDetail(json);
//   const homeGatewaySeedError = Convert.toHomeGatewaySeedError(json);
//   const homeGatewaySeedGet = Convert.toHomeGatewaySeedGet(json);
//   const homeGatewaySeedLogEntry = Convert.toHomeGatewaySeedLogEntry(json);
//   const homeGatewaySeedLookup = Convert.toHomeGatewaySeedLookup(json);
//   const homeGatewaySeedLookupResult = Convert.toHomeGatewaySeedLookupResult(json);
//   const homeGatewaySeedMention = Convert.toHomeGatewaySeedMention(json);
//   const homeGatewaySeedMove = Convert.toHomeGatewaySeedMove(json);
//   const homeGatewaySeedNoteCommand = Convert.toHomeGatewaySeedNoteCommand(json);
//   const homeGatewaySeedResult = Convert.toHomeGatewaySeedResult(json);
//   const homeGatewaySeedStatus = Convert.toHomeGatewaySeedStatus(json);
//   const homeGatewaySeedVerb = Convert.toHomeGatewaySeedVerb(json);
//   const homeGatewaySeedWait = Convert.toHomeGatewaySeedWait(json);
//   const homeGatewaySeedWaitAction = Convert.toHomeGatewaySeedWaitAction(json);
//   const homeGatewaySeedWaitEndCommand = Convert.toHomeGatewaySeedWaitEndCommand(json);
//   const homeGatewaySentPlanMark = Convert.toHomeGatewaySentPlanMark(json);
//   const homeGatewaySession = Convert.toHomeGatewaySession(json);
//   const homeGatewaySessionClose = Convert.toHomeGatewaySessionClose(json);
//   const homeGatewaySessionCloseResult = Convert.toHomeGatewaySessionCloseResult(json);
//   const homeGatewaySessionFile = Convert.toHomeGatewaySessionFile(json);
//   const homeGatewaySessionFileUse = Convert.toHomeGatewaySessionFileUse(json);
//   const homeGatewaySessionFiles = Convert.toHomeGatewaySessionFiles(json);
//   const homeGatewaySessionFilesResult = Convert.toHomeGatewaySessionFilesResult(json);
//   const homeGatewaySessionKind = Convert.toHomeGatewaySessionKind(json);
//   const homeGatewaySessionReopen = Convert.toHomeGatewaySessionReopen(json);
//   const homeGatewaySessionReopenResult = Convert.toHomeGatewaySessionReopenResult(json);
//   const homeGatewaySessionSettle = Convert.toHomeGatewaySessionSettle(json);
//   const homeGatewaySessionSettleResult = Convert.toHomeGatewaySessionSettleResult(json);
//   const homeGatewaySessionState = Convert.toHomeGatewaySessionState(json);
//   const homeGatewaySessions = Convert.toHomeGatewaySessions(json);
//   const homeGatewaySessionsClosed = Convert.toHomeGatewaySessionsClosed(json);
//   const homeGatewaySessionsClosedResult = Convert.toHomeGatewaySessionsClosedResult(json);
//   const homeGatewayShareDiscard = Convert.toHomeGatewayShareDiscard(json);
//   const homeGatewayShareDiscardResult = Convert.toHomeGatewayShareDiscardResult(json);
//   const homeGatewayShareFile = Convert.toHomeGatewayShareFile(json);
//   const homeGatewayShareFileResult = Convert.toHomeGatewayShareFileResult(json);
//   const homeGatewayShareSend = Convert.toHomeGatewayShareSend(json);
//   const homeGatewayShareSendResult = Convert.toHomeGatewayShareSendResult(json);
//   const homeGatewaySurfaceAction = Convert.toHomeGatewaySurfaceAction(json);
//   const homeGatewaySurfaceActionResult = Convert.toHomeGatewaySurfaceActionResult(json);
//   const homeGatewaySurfaceChanged = Convert.toHomeGatewaySurfaceChanged(json);
//   const homeGatewaySurfaceClose = Convert.toHomeGatewaySurfaceClose(json);
//   const homeGatewaySurfaceOpen = Convert.toHomeGatewaySurfaceOpen(json);
//   const homeGatewayUnserved = Convert.toHomeGatewayUnserved(json);
//   const homeGatewayWaitCondition = Convert.toHomeGatewayWaitCondition(json);
//   const homeGatewayWaitConditionKind = Convert.toHomeGatewayWaitConditionKind(json);
//   const homeGatewayWaitEnd = Convert.toHomeGatewayWaitEnd(json);
//   const homeGatewayWaitEndCause = Convert.toHomeGatewayWaitEndCause(json);
//   const homeGatewayWaitWakes = Convert.toHomeGatewayWaitWakes(json);
//   const homeGatewayWakeCheck = Convert.toHomeGatewayWakeCheck(json);
//   const homeGatewayWakeCheckState = Convert.toHomeGatewayWakeCheckState(json);
//   const homeGatewayWelcome = Convert.toHomeGatewayWelcome(json);
//   const submitPrompt = Convert.toSubmitPrompt(json);
//   const submitResult = Convert.toSubmitResult(json);
//   const terminalAttach = Convert.toTerminalAttach(json);
//   const terminalCredit = Convert.toTerminalCredit(json);
//   const terminalDetach = Convert.toTerminalDetach(json);
//   const terminalEnded = Convert.toTerminalEnded(json);
//   const terminalError = Convert.toTerminalError(json);
//   const terminalFocus = Convert.toTerminalFocus(json);
//   const terminalInput = Convert.toTerminalInput(json);
//   const terminalResize = Convert.toTerminalResize(json);
//   const terminalResized = Convert.toTerminalResized(json);
//   const terminalScreen = Convert.toTerminalScreen(json);
//
// These functions will throw an error if the JSON doesn't
// match the expected interface, even if the JSON is valid.

export interface HomeGatewayApprovalRule {
    id:      string;
    made_at: Date;
    made_in: string;
    pattern: string;
    scope:   HomeGatewayApprovalRuleScope;
    tool:    string;
    [property: string]: any;
}

export enum HomeGatewayApprovalRuleScope {
    Always = "always",
    Session = "session",
    Unknown = "unknown",
}

export interface HomeGatewayApprovalRuleRevoke {
    cmd:        HomeGatewayApprovalRuleRevokeCmd;
    id:         string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayApprovalRuleRevokeCmd {
    ApprovalRuleRevoke = "approval_rule_revoke",
}

export interface HomeGatewayApprovalRules {
    cmd:        HomeGatewayApprovalRulesCmd;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayApprovalRulesCmd {
    ApprovalRules = "approval_rules",
}

export interface HomeGatewayArtifactBox {
    height: number;
    width:  number;
    x:      number;
    y:      number;
    [property: string]: any;
}

export interface HomeGatewayArtifactChanged {
    artifact_id: string;
    event:       HomeGatewayArtifactChangedEvent;
    receiver?:   boolean;
    version:     number;
    withdrawn?:  boolean;
    [property: string]: any;
}

export enum HomeGatewayArtifactChangedEvent {
    ArtifactChanged = "artifact_changed",
}

export interface HomeGatewayArtifactChunk {
    artifact_id: string;
    data_base64: string;
    event:       HomeGatewayArtifactChunkEvent;
    offset:      number;
    policy:      string;
    request_id:  string;
    sha256:      string;
    size:        number;
    version:     number;
    width?:      number;
    [property: string]: any;
}

export enum HomeGatewayArtifactChunkEvent {
    ArtifactChunk = "artifact_chunk",
}

export interface HomeGatewayArtifactClose {
    artifact_id: string;
    cmd:         HomeGatewayArtifactCloseCmd;
    [property: string]: any;
}

export enum HomeGatewayArtifactCloseCmd {
    ArtifactClose = "artifact_close",
}

export interface HomeGatewayArtifactComment {
    box:     Box;
    path:    string;
    text:    string;
    version: number;
    words:   string;
    [property: string]: any;
}

export interface Box {
    height: number;
    width:  number;
    x:      number;
    y:      number;
    [property: string]: any;
}

export interface HomeGatewayArtifactCommentCommand {
    artifact_id: string;
    cmd:         HomeGatewayArtifactCommentCommandCmd;
    comments:    CommentElement[];
    request_id:  string;
    window:      Window;
    [property: string]: any;
}

export enum HomeGatewayArtifactCommentCommandCmd {
    ArtifactComment = "artifact_comment",
}

export interface CommentElement {
    box:     Box;
    path:    string;
    text:    string;
    version: number;
    words:   string;
    [property: string]: any;
}

export interface Window {
    height: number;
    width:  number;
    [property: string]: any;
}

export interface HomeGatewayArtifactCommentResult {
    artifact_id: string;
    error?:      string;
    event:       HomeGatewayArtifactCommentResultEvent;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayArtifactCommentResultEvent {
    ArtifactCommentResult = "artifact_comment_result",
}

export interface HomeGatewayArtifactError {
    artifact_id: string;
    event:       HomeGatewayArtifactErrorEvent;
    message:     string;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayArtifactErrorEvent {
    ArtifactError = "artifact_error",
}

export interface HomeGatewayArtifactGet {
    artifact_id: string;
    cmd:         HomeGatewayArtifactGetCmd;
    offset:      number;
    request_id:  string;
    version?:    number;
    [property: string]: any;
}

export enum HomeGatewayArtifactGetCmd {
    ArtifactGet = "artifact_get",
}

export interface HomeGatewayArtifactOpen {
    artifact_id: string;
    cmd:         HomeGatewayArtifactOpenCmd;
    [property: string]: any;
}

export enum HomeGatewayArtifactOpenCmd {
    ArtifactOpen = "artifact_open",
}

export interface HomeGatewayArtifactWindow {
    height: number;
    width:  number;
    [property: string]: any;
}

export interface HomeGatewayAsk {
    bot?:             string;
    chief?:           boolean;
    command_blocks?:  CommandBlockElement[];
    commands?:        CommandElement[];
    created_at:       Date;
    crew_member?:     string;
    files?:           CommandElement[];
    id:               string;
    max_frame_bytes?: number;
    parts:            PartElement[];
    re?:              Re;
    reply?:           Reply;
    routine?:         string;
    runs_at?:         RunsAt;
    seed_id?:         string;
    seed_slug?:       string;
    seed_title?:      string;
    session_id:       string;
    stranded?:        boolean;
    subject:          string;
    too_large_bytes?: number;
    views?:           string[];
    [property: string]: any;
}

export interface CommandBlockElement {
    file?:   string;
    index:   number;
    machine: string;
    path:    string;
    runs?:   RunElement[];
    shell?:  string;
    tail?:   boolean;
    [property: string]: any;
}

export interface RunElement {
    duration_ms?: number;
    exit_code?:   number;
    machine:      string;
    run:          number;
    state:        HomeGatewayAskCommandRunState;
    why?:         string;
    [property: string]: any;
}

export enum HomeGatewayAskCommandRunState {
    Ended = "ended",
    NotEnded = "not_ended",
    Refused = "refused",
    Running = "running",
    Unknown = "unknown",
}

export interface CommandElement {
    machine: string;
    path:    string;
    text:    string;
    [property: string]: any;
}

export interface PartElement {
    amended_at?: Date;
    markdown?:   string;
    question?:   Question;
    [property: string]: any;
}

export interface Question {
    choices:      ChoiceElement[];
    context?:     string;
    default?:     Default;
    key:          string;
    kind:         HomeGatewayAskQuestionKind;
    number?:      Number;
    prompt:       string;
    recommended?: string;
    when?:        WhenElement[];
    [property: string]: any;
}

export interface ChoiceElement {
    description?: string;
    label:        string;
    [property: string]: any;
}

export interface Default {
    choice: string;
    due_at: Date;
    [property: string]: any;
}

export enum HomeGatewayAskQuestionKind {
    Any = "any",
    File = "file",
    Number = "number",
    One = "one",
    Text = "text",
    Unknown = "unknown",
}

export interface Number {
    integer?: boolean;
    max?:     number;
    min?:     number;
    [property: string]: any;
}

export interface WhenElement {
    key:   string;
    op:    HomeGatewayAskWhenOp;
    value: string;
    [property: string]: any;
}

export enum HomeGatewayAskWhenOp {
    Eq = "eq",
    Neq = "neq",
    Unknown = "unknown",
}

export interface Re {
    answer?:      string;
    answered_at?: Date;
    answered_by?: string;
    ask_id:       string;
    subject?:     string;
    [property: string]: any;
}

export interface Reply {
    answered_at:       Date;
    answers:           AnswerElement[];
    attachment_names?: string[];
    dismissed?:        boolean;
    note?:             string;
    [property: string]: any;
}

export interface AnswerElement {
    artifact?:         Artifact;
    attachment_names?: string[];
    attachments?:      string[];
    condition?:        string;
    key:               string;
    other?:            string;
    picked:            string[];
    text?:             string;
    [property: string]: any;
}

export interface Artifact {
    artifact_id: string;
    version:     number;
    [property: string]: any;
}

export interface RunsAt {
    machine: string;
    path:    string;
    [property: string]: any;
}

export interface HomeGatewayAskAnswer {
    artifact?:         Artifact;
    attachment_names?: string[];
    attachments?:      string[];
    condition?:        string;
    key:               string;
    other?:            string;
    picked:            string[];
    text?:             string;
    [property: string]: any;
}

export interface HomeGatewayAskAnswerArtifact {
    artifact_id: string;
    version:     number;
    [property: string]: any;
}

export interface HomeGatewayAskAnswerCommand {
    answers:         AnswerElement[];
    artifacts_seen?: Artifact[];
    ask_id:          string;
    attachments?:    string[];
    cmd:             HomeGatewayAskAnswerCommandCmd;
    note?:           string;
    request_id:      string;
    to_chief?:       boolean;
    [property: string]: any;
}

export enum HomeGatewayAskAnswerCommandCmd {
    AskAnswer = "ask_answer",
}

export interface HomeGatewayAskAnswerResult {
    ask_id:     string;
    error?:     string;
    event:      HomeGatewayAskAnswerResultEvent;
    gone?:      boolean;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskAnswerResultEvent {
    AskAnswerResult = "ask_answer_result",
}

export interface HomeGatewayAskChoice {
    description?: string;
    label:        string;
    [property: string]: any;
}

export interface HomeGatewayAskCommandBlock {
    file?:   string;
    index:   number;
    machine: string;
    path:    string;
    runs?:   RunElement[];
    shell?:  string;
    tail?:   boolean;
    [property: string]: any;
}

export interface HomeGatewayAskCommandOpen {
    ask_id:     string;
    cmd:        HomeGatewayAskCommandOpenCmd;
    cols:       number;
    index:      number;
    request_id: string;
    rows:       number;
    [property: string]: any;
}

export enum HomeGatewayAskCommandOpenCmd {
    AskCommandOpen = "ask_command_open",
}

export interface HomeGatewayAskCommandOpenResult {
    ask_id:       string;
    error?:       string;
    event:        HomeGatewayAskCommandOpenResultEvent;
    index:        number;
    machine?:     string;
    path?:        string;
    request_id:   string;
    shown?:       boolean;
    terminal_id?: string;
    [property: string]: any;
}

export enum HomeGatewayAskCommandOpenResultEvent {
    AskCommandOpenResult = "ask_command_open_result",
}

export interface HomeGatewayAskCommandRun {
    duration_ms?: number;
    exit_code?:   number;
    machine:      string;
    run:          number;
    state:        HomeGatewayAskCommandRunState;
    why?:         string;
    [property: string]: any;
}

export interface HomeGatewayAskDefault {
    choice: string;
    due_at: Date;
    [property: string]: any;
}

export interface HomeGatewayAskDismissCommand {
    ask_id:     string;
    cmd:        HomeGatewayAskDismissCommandCmd;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskDismissCommandCmd {
    AskDismiss = "ask_dismiss",
}

export interface HomeGatewayAskDismissResult {
    ask_id:     string;
    error?:     string;
    event:      HomeGatewayAskDismissResultEvent;
    gone?:      boolean;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskDismissResultEvent {
    AskDismissResult = "ask_dismiss_result",
}

export interface HomeGatewayAskEvent {
    ask:   Ask;
    event: HomeGatewayAskEventEvent;
    [property: string]: any;
}

export interface Ask {
    bot?:             string;
    chief?:           boolean;
    command_blocks?:  CommandBlockElement[];
    commands?:        CommandElement[];
    created_at:       Date;
    crew_member?:     string;
    files?:           CommandElement[];
    id:               string;
    max_frame_bytes?: number;
    parts:            PartElement[];
    re?:              Re;
    reply?:           Reply;
    routine?:         string;
    runs_at?:         RunsAt;
    seed_id?:         string;
    seed_slug?:       string;
    seed_title?:      string;
    session_id:       string;
    stranded?:        boolean;
    subject:          string;
    too_large_bytes?: number;
    views?:           string[];
    [property: string]: any;
}

export enum HomeGatewayAskEventEvent {
    Ask = "ask",
}

export interface HomeGatewayAskFile {
    machine: string;
    path:    string;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewayAskImage {
    ask_id:     string;
    cmd:        HomeGatewayAskImageCmd;
    offset:     number;
    request_id: string;
    src:        string;
    [property: string]: any;
}

export enum HomeGatewayAskImageCmd {
    AskImage = "ask_image",
}

export interface HomeGatewayAskImageChunk {
    data_base64: string;
    event:       HomeGatewayAskImageChunkEvent;
    mime_type:   string;
    offset:      number;
    request_id:  string;
    size:        number;
    [property: string]: any;
}

export enum HomeGatewayAskImageChunkEvent {
    AskImageChunk = "ask_image_chunk",
}

export interface HomeGatewayAskImageError {
    event:      HomeGatewayAskImageErrorEvent;
    message:    string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskImageErrorEvent {
    AskImageError = "ask_image_error",
}

export interface HomeGatewayAskNumberSpec {
    integer?: boolean;
    max?:     number;
    min?:     number;
    [property: string]: any;
}

export interface HomeGatewayAskPart {
    amended_at?: Date;
    markdown?:   string;
    question?:   Question;
    [property: string]: any;
}

export interface HomeGatewayAskPlace {
    machine: string;
    path:    string;
    [property: string]: any;
}

export interface HomeGatewayAskQuestion {
    choices:      ChoiceElement[];
    context?:     string;
    default?:     Default;
    key:          string;
    kind:         HomeGatewayAskQuestionKind;
    number?:      Number;
    prompt:       string;
    recommended?: string;
    when?:        WhenElement[];
    [property: string]: any;
}

export interface HomeGatewayAskReply {
    answered_at:       Date;
    answers:           AnswerElement[];
    attachment_names?: string[];
    dismissed?:        boolean;
    note?:             string;
    [property: string]: any;
}

export interface HomeGatewayAskSeedMentions {
    ask_id:     string;
    cmd:        HomeGatewayAskSeedMentionsCmd;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskSeedMentionsCmd {
    AskSeedMentions = "ask_seed_mentions",
}

export interface HomeGatewayAskSeedMentionsResult {
    error?:     string;
    event:      HomeGatewayAskSeedMentionsResultEvent;
    mentions:   MentionElement[];
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAskSeedMentionsResultEvent {
    AskSeedMentionsResult = "ask_seed_mentions_result",
}

export interface MentionElement {
    seed_id: string;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewayAskThread {
    answer?:      string;
    answered_at?: Date;
    answered_by?: string;
    ask_id:       string;
    subject?:     string;
    [property: string]: any;
}

export interface HomeGatewayAskWhen {
    key:   string;
    op:    HomeGatewayAskWhenOp;
    value: string;
    [property: string]: any;
}

export interface HomeGatewayAsks {
    event: HomeGatewayAsksEvent;
    ids:   string[];
    [property: string]: any;
}

export enum HomeGatewayAsksEvent {
    Asks = "asks",
}

export interface HomeGatewayAttachmentDiscard {
    attachment_id: string;
    cmd:           HomeGatewayAttachmentDiscardCmd;
    request_id:    string;
    [property: string]: any;
}

export enum HomeGatewayAttachmentDiscardCmd {
    AttachmentDiscard = "attachment_discard",
}

export interface HomeGatewayAttachmentDiscardResult {
    error?:     string;
    event:      HomeGatewayAttachmentDiscardResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayAttachmentDiscardResultEvent {
    AttachmentDiscardResult = "attachment_discard_result",
}

export interface HomeGatewayAttachmentOwner {
    id:   string;
    kind: HomeGatewayAttachmentOwnerKind;
    [property: string]: any;
}

export enum HomeGatewayAttachmentOwnerKind {
    Ask = "ask",
    Chat = "chat",
}

export interface HomeGatewayAttachmentPut {
    attachment_id: string;
    cmd:           HomeGatewayAttachmentPutCmd;
    data_base64:   string;
    is_last:       boolean;
    name:          string;
    offset:        number;
    owner:         Owner;
    request_id:    string;
    [property: string]: any;
}

export enum HomeGatewayAttachmentPutCmd {
    AttachmentPut = "attachment_put",
}

export interface Owner {
    id:   string;
    kind: HomeGatewayAttachmentOwnerKind;
    [property: string]: any;
}

export interface HomeGatewayAttachmentPutResult {
    bytes?:      number;
    error?:      string;
    event:       HomeGatewayAttachmentPutResultEvent;
    height?:     number;
    media_type?: string;
    next_offset: number;
    request_id:  string;
    width?:      number;
    [property: string]: any;
}

export enum HomeGatewayAttachmentPutResultEvent {
    AttachmentPutResult = "attachment_put_result",
}

export interface HomeGatewayAttnData {
    changes: ChangeElement[];
    event:   HomeGatewayAttnDataEvent;
    [property: string]: any;
}

export interface ChangeElement {
    path:      string[];
    value?:    any;
    withheld?: boolean;
    [property: string]: any;
}

export enum HomeGatewayAttnDataEvent {
    AttnData = "attn_data",
}

export interface HomeGatewayCardConfirm {
    lead:  string;
    title: string;
    yes:   string;
    [property: string]: any;
}

export interface HomeGatewayCardOpens {
    session?: string;
    url?:     string;
    [property: string]: any;
}

export interface HomeGatewayCardScreen {
    name:     string;
    script?:  string;
    surface?: string;
    [property: string]: any;
}

export interface HomeGatewayCardSource {
    files:       { [key: string]: string };
    local_data?: LocalDatumElement[];
    screens:     ScreenElement[];
    version:     number;
    [property: string]: any;
}

export interface LocalDatumElement {
    in:   HomeGatewayModuleDataIn;
    name: string;
    [property: string]: any;
}

export enum HomeGatewayModuleDataIn {
    Machine = "machine",
    Window = "window",
}

export interface ScreenElement {
    name:     string;
    script?:  string;
    surface?: string;
    [property: string]: any;
}

export interface HomeGatewayCardUnwatch {
    cmd:    HomeGatewayCardUnwatchCmd;
    module: string;
    [property: string]: any;
}

export enum HomeGatewayCardUnwatchCmd {
    CardUnwatch = "card_unwatch",
}

export interface HomeGatewayCardWatch {
    cmd:       HomeGatewayCardWatchCmd;
    module:    string;
    subjects?: any[];
    wants?:    Array<string[]>;
    [property: string]: any;
}

export enum HomeGatewayCardWatchCmd {
    CardWatch = "card_watch",
}

export interface HomeGatewayChatAgent {
    id:    string;
    logo?: string;
    name:  string;
    [property: string]: any;
}

export interface HomeGatewayChatApprove {
    call:       string;
    choice:     HomeGatewayChatApprovalChoice;
    cmd:        HomeGatewayChatApproveCmd;
    patterns?:  string[];
    request_id: string;
    session_id: string;
    words?:     string;
    [property: string]: any;
}

export enum HomeGatewayChatApprovalChoice {
    Always = "always",
    Now = "now",
    Refuse = "refuse",
    Session = "session",
}

export enum HomeGatewayChatApproveCmd {
    ChatApprove = "chat_approve",
}

export interface HomeGatewayChatApproveResult {
    error?:     string;
    event:      HomeGatewayChatApproveResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatApproveResultEvent {
    ChatApproveResult = "chat_approve_result",
}

export interface HomeGatewayChatBackground {
    call:       string;
    cmd:        HomeGatewayChatBackgroundCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatBackgroundCmd {
    ChatBackground = "chat_background",
}

export interface HomeGatewayChatBringBack {
    cmd:        HomeGatewayChatBringBackCmd;
    go_back:    number;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatBringBackCmd {
    ChatBringBack = "chat_bring_back",
}

export interface HomeGatewayChatCallStop {
    call:       string;
    cmd:        HomeGatewayChatCallStopCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatCallStopCmd {
    ChatCallStop = "chat_call_stop",
}

export interface HomeGatewayChatContinue {
    cmd:        HomeGatewayChatContinueCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatContinueCmd {
    ChatContinue = "chat_continue",
}

export interface HomeGatewayChatDismissFailure {
    cmd:        HomeGatewayChatDismissFailureCmd;
    request_id: string;
    session_id: string;
    target?:    HomeGatewayChatDismissTarget;
    [property: string]: any;
}

export enum HomeGatewayChatDismissFailureCmd {
    ChatDismissFailure = "chat_dismiss_failure",
}

export enum HomeGatewayChatDismissTarget {
    Pick = "pick",
    Run = "run",
}

export interface HomeGatewayChatDraft {
    generation: number;
    pictures:   PictureElement[];
    session_id: string;
    text:       string;
    [property: string]: any;
}

export interface PictureElement {
    height: number;
    id:     string;
    width:  number;
    [property: string]: any;
}

export interface HomeGatewayChatDraftChanged {
    draft: Draft;
    event: HomeGatewayChatDraftChangedEvent;
    [property: string]: any;
}

export interface Draft {
    generation: number;
    pictures:   PictureElement[];
    session_id: string;
    text:       string;
    [property: string]: any;
}

export enum HomeGatewayChatDraftChangedEvent {
    ChatDraft = "chat_draft",
}

export interface HomeGatewayChatDraftPicture {
    height: number;
    id:     string;
    width:  number;
    [property: string]: any;
}

export interface HomeGatewayChatDraftSave {
    cmd:        HomeGatewayChatDraftSaveCmd;
    generation: number;
    pictures:   string[];
    request_id: string;
    session_id: string;
    text:       string;
    [property: string]: any;
}

export enum HomeGatewayChatDraftSaveCmd {
    ChatDraftSave = "chat_draft_save",
}

export interface HomeGatewayChatDraftSaveResult {
    closed?:    boolean;
    error?:     string;
    event:      HomeGatewayChatDraftSaveResultEvent;
    generation: number;
    request_id: string;
    stale?:     boolean;
    [property: string]: any;
}

export enum HomeGatewayChatDraftSaveResultEvent {
    ChatDraftSaveResult = "chat_draft_save_result",
}

export interface HomeGatewayChatDrafts {
    drafts: Draft[];
    event:  HomeGatewayChatDraftsEvent;
    [property: string]: any;
}

export enum HomeGatewayChatDraftsEvent {
    ChatDrafts = "chat_drafts",
}

export interface HomeGatewayChatFailure {
    details?:   string;
    kind:       HomeGatewayChatFailureKind;
    limit?:     string;
    model?:     string;
    resets_at?: number;
    steps:      HomeGatewayChatFailureStep[];
    text:       string;
    [property: string]: any;
}

export enum HomeGatewayChatFailureKind {
    AgentExited = "agent_exited",
    AgentSilent = "agent_silent",
    AttnFailed = "attn_failed",
    ContextFull = "context_full",
    KeyRefused = "key_refused",
    ModeFailed = "mode_failed",
    ModelNotOffered = "model_not_offered",
    NoCredit = "no_credit",
    NotStarted = "not_started",
    Overloaded = "overloaded",
    RateLimited = "rate_limited",
    SignedOut = "signed_out",
    StorageFailed = "storage_failed",
    SwitchFailed = "switch_failed",
    Unknown = "unknown",
}

export enum HomeGatewayChatFailureStep {
    ChooseModel = "choose_model",
    Compact = "compact",
    Connect = "connect",
    Details = "details",
    Install = "install",
    Restart = "restart",
    Retry = "retry",
    SignIn = "sign_in",
    SwitchModel = "switch_model",
    Unknown = "unknown",
    Wait = "wait",
}

export interface HomeGatewayChatFileBring {
    attachment_id: string;
    cmd:           HomeGatewayChatFileBringCmd;
    request_id:    string;
    session_id:    string;
    [property: string]: any;
}

export enum HomeGatewayChatFileBringCmd {
    ChatFileBring = "chat_file_bring",
}

export interface HomeGatewayChatFileBringResult {
    error?:     string;
    event:      HomeGatewayChatFileBringResultEvent;
    path?:      string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatFileBringResultEvent {
    ChatFileBringResult = "chat_file_bring_result",
}

export interface HomeGatewayChatFileDiff {
    cmd:        HomeGatewayChatFileDiffCmd;
    path:       string;
    place?:     number;
    request_id: string;
    restored?:  number;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatFileDiffCmd {
    ChatFileDiff = "chat_file_diff",
}

export interface HomeGatewayChatModel {
    agent?:     string;
    cmd:        HomeGatewayChatModelCmd;
    effort?:    string;
    model:      string;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatModelCmd {
    ChatModel = "chat_model",
}

export interface HomeGatewayChatModels {
    agent?:     string;
    cmd:        HomeGatewayChatModelsCmd;
    renew?:     boolean;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatModelsCmd {
    ChatModels = "chat_models",
}

export interface HomeGatewayChatModelsResult {
    agent?:     string;
    agents?:    AgentElement[];
    error?:     string;
    event:      HomeGatewayChatModelsResultEvent;
    groups?:    GroupElement[];
    machine?:   string;
    request_id: string;
    status?:    HomeGatewayChatAgentStatus;
    [property: string]: any;
}

export interface AgentElement {
    id:    string;
    logo?: string;
    name:  string;
    [property: string]: any;
}

export enum HomeGatewayChatModelsResultEvent {
    ChatModelsResult = "chat_models_result",
}

export interface GroupElement {
    detail?:   string;
    models:    ModelElement[];
    name?:     string;
    unusable?: string;
    [property: string]: any;
}

export interface ModelElement {
    default_effort?: string;
    efforts:         string[];
    id:              string;
    more?:           boolean;
    name:            string;
    price?:          string;
    [property: string]: any;
}

export enum HomeGatewayChatAgentStatus {
    Ready = "ready",
    SignedOut = "signed_out",
    Unavailable = "unavailable",
    Unknown = "unknown",
}

export interface HomeGatewayChatNote {
    back_to:    number;
    cmd:        HomeGatewayChatNoteCmd;
    place?:     number;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatNoteCmd {
    ChatNote = "chat_note",
}

export interface HomeGatewayChatPicture {
    cmd:        HomeGatewayChatPictureCmd;
    offset:     number;
    picture_id: string;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatPictureCmd {
    ChatPicture = "chat_picture",
}

export interface HomeGatewayChatPictureChunk {
    data_base64: string;
    event:       HomeGatewayChatPictureChunkEvent;
    mime_type:   string;
    offset:      number;
    request_id:  string;
    size:        number;
    [property: string]: any;
}

export enum HomeGatewayChatPictureChunkEvent {
    ChatPictureChunk = "chat_picture_chunk",
}

export interface HomeGatewayChatPictureError {
    event:      HomeGatewayChatPictureErrorEvent;
    message:    string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatPictureErrorEvent {
    ChatPictureError = "chat_picture_error",
}

export interface HomeGatewayChatPointFiles {
    back_to:    number;
    cmd:        HomeGatewayChatPointFilesCmd;
    place?:     number;
    request_id: string;
    restored?:  number;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatPointFilesCmd {
    ChatPointFiles = "chat_point_files",
}

export interface HomeGatewayChatResult {
    error?:     string;
    event:      HomeGatewayChatResultEvent;
    failure?:   Failure;
    files?:     Files;
    note?:      string;
    request_id: string;
    rules?:     RuleElement[];
    [property: string]: any;
}

export enum HomeGatewayChatResultEvent {
    ChatResult = "chat_result",
}

export interface Failure {
    details?:   string;
    kind:       HomeGatewayChatFailureKind;
    limit?:     string;
    model?:     string;
    resets_at?: number;
    steps:      HomeGatewayChatFailureStep[];
    text:       string;
    [property: string]: any;
}

export interface Files {
    added:    number;
    changes:  number;
    left_out: number;
    removed:  number;
    [property: string]: any;
}

export interface RuleElement {
    id:      string;
    made_at: Date;
    made_in: string;
    pattern: string;
    scope:   HomeGatewayApprovalRuleScope;
    tool:    string;
    [property: string]: any;
}

export interface HomeGatewayChatRows {
    aside?:     number;
    cmd:        HomeGatewayChatRowsCmd;
    from?:      number;
    limit?:     number;
    place?:     number;
    request_id: string;
    session_id: string;
    to?:        number;
    waiting?:   boolean;
    work?:      string;
    [property: string]: any;
}

export enum HomeGatewayChatRowsCmd {
    ChatRows = "chat_rows",
}

export interface HomeGatewayChatRowsResult {
    error:      string;
    event:      HomeGatewayChatRowsResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatRowsResultEvent {
    ChatRowsResult = "chat_rows_result",
}

export interface HomeGatewayChatStop {
    cmd:        HomeGatewayChatStopCmd;
    request_id: string;
    session_id: string;
    target:     Target;
    [property: string]: any;
}

export enum HomeGatewayChatStopCmd {
    ChatStop = "chat_stop",
}

export interface Target {
    conversation: string;
    entry:        number;
    [property: string]: any;
}

export interface HomeGatewayChatStopTarget {
    conversation: string;
    entry:        number;
    [property: string]: any;
}

export interface HomeGatewayChatTree {
    cmd:        HomeGatewayChatTreeCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatTreeCmd {
    ChatTree = "chat_tree",
}

export interface HomeGatewayChatWatch {
    cmd:        HomeGatewayChatWatchCmd;
    courier:    string;
    resume?:    number;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayChatWatchCmd {
    ChatWatch = "chat_watch",
}

export interface HomeGatewayCheckTally {
    confirmed: number;
    total:     number;
    [property: string]: any;
}

export interface HomeGatewayClosedDispatcher {
    agent:                  string;
    delegation_role?:       DelegationRole;
    dispatcher_session_id?: string;
    id:                     string;
    title:                  string;
    [property: string]: any;
}

export interface DelegationRole {
    builtin?: string;
    icon?:    string;
    name:     string;
    [property: string]: any;
}

export interface HomeGatewayClosedLogo {
    agent_logo: string;
    id:         string;
    [property: string]: any;
}

export interface HomeGatewayClosedWorker {
    id:          string;
    worker_seed: string;
    [property: string]: any;
}

export interface HomeGatewayCourierACK {
    applied: number;
    cmd:     HomeGatewayCourierACKCmd;
    courier: string;
    [property: string]: any;
}

export enum HomeGatewayCourierACKCmd {
    CourierACK = "courier_ack",
}

export interface HomeGatewayCourierClose {
    cmd:     HomeGatewayCourierCloseCmd;
    courier: string;
    [property: string]: any;
}

export enum HomeGatewayCourierCloseCmd {
    CourierClose = "courier_close",
}

export interface HomeGatewayCourierEnded {
    courier:  string;
    event:    HomeGatewayCourierEndedEvent;
    outpost?: string;
    reason:   string;
    [property: string]: any;
}

export enum HomeGatewayCourierEndedEvent {
    CourierEnded = "courier_ended",
}

export interface HomeGatewayCrewMemberBetweenSessions {
    chief?:                boolean;
    crew_member:           string;
    crew_member_icon?:     string;
    crew_member_icon_png?: string;
    crew_member_name:      string;
    [property: string]: any;
}

export interface HomeGatewayCrewStart {
    cmd:         HomeGatewayCrewStartCmd;
    crew_member: string;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayCrewStartCmd {
    CrewStart = "crew_start",
}

export interface HomeGatewayCrewStartResult {
    crew_member: string;
    error?:      string;
    event:       HomeGatewayCrewStartResultEvent;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayCrewStartResultEvent {
    CrewStartResult = "crew_start_result",
}

export interface HomeGatewayDataChange {
    path:      string[];
    value?:    any;
    withheld?: boolean;
    [property: string]: any;
}

export interface HomeGatewayDelegationRole {
    builtin?: string;
    icon?:    string;
    name:     string;
    [property: string]: any;
}

export interface HomeGatewayFileChunk {
    cmd:        HomeGatewayFileChunkCmd;
    file:       string;
    length:     number;
    offset:     number;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayFileChunkCmd {
    FileChunk = "file_chunk",
}

export interface HomeGatewayFileClose {
    cmd:  HomeGatewayFileCloseCmd;
    file: string;
    [property: string]: any;
}

export enum HomeGatewayFileCloseCmd {
    FileClose = "file_close",
}

export interface HomeGatewayFileCommentCommand {
    cmd:                HomeGatewayFileCommentCommandCmd;
    id:                 string;
    is_passage_unique?: boolean;
    passage?:           string;
    request_id:         string;
    shown_by:           ShownBy;
    target:             string;
    text:               string;
    [property: string]: any;
}

export enum HomeGatewayFileCommentCommandCmd {
    FileComment = "file_comment",
}

export interface ShownBy {
    ask_id?:      string;
    entry_id?:    string;
    module?:      string;
    module_data?: string;
    notebook?:    string;
    seed_id?:     string;
    session_id?:  string;
    surface_id?:  string;
    [property: string]: any;
}

export interface HomeGatewayFileCommentMessage {
    at:      Date;
    by:      string;
    id:      string;
    is_user: boolean;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewayFileCommentResult {
    error?:        string;
    event:         HomeGatewayFileCommentResultEvent;
    is_on_file:    boolean;
    is_on_passage: boolean;
    request_id:    string;
    sent_to:       string[];
    [property: string]: any;
}

export enum HomeGatewayFileCommentResultEvent {
    FileCommentResult = "file_comment_result",
}

export interface HomeGatewayFileCommentThread {
    id:              string;
    is_passage_gone: boolean;
    is_resolved:     boolean;
    messages:        MessageElement[];
    quote:           string;
    [property: string]: any;
}

export interface MessageElement {
    at:      Date;
    by:      string;
    id:      string;
    is_user: boolean;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewayFileComments {
    cmd:        HomeGatewayFileCommentsCmd;
    request_id: string;
    shown_by:   ShownBy;
    target:     string;
    [property: string]: any;
}

export enum HomeGatewayFileCommentsCmd {
    FileComments = "file_comments",
}

export interface HomeGatewayFileCommentsResult {
    error?:       string;
    event:        HomeGatewayFileCommentsResultEvent;
    goes_to:      string[];
    no_receiver?: string;
    request_id:   string;
    threads:      ThreadElement[];
    [property: string]: any;
}

export enum HomeGatewayFileCommentsResultEvent {
    FileCommentsResult = "file_comments_result",
}

export interface ThreadElement {
    id:              string;
    is_passage_gone: boolean;
    is_resolved:     boolean;
    messages:        MessageElement[];
    quote:           string;
    [property: string]: any;
}

export interface HomeGatewayFileError {
    event:      HomeGatewayFileErrorEvent;
    message:    string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayFileErrorEvent {
    FileError = "file_error",
}

export interface HomeGatewayFileOpen {
    cmd:        HomeGatewayFileOpenCmd;
    request_id: string;
    shown_by:   ShownBy;
    target:     string;
    [property: string]: any;
}

export enum HomeGatewayFileOpenCmd {
    FileOpen = "file_open",
}

export interface HomeGatewayFileOpened {
    bytes:          number;
    copy_made_at?:  Date;
    event:          HomeGatewayFileOpenedEvent;
    file:           string;
    kind:           HomeGatewayFileKind;
    media_type:     string;
    name:           string;
    notebook_path?: string;
    request_id:     string;
    session_path?:  string;
    version:        string;
    [property: string]: any;
}

export enum HomeGatewayFileOpenedEvent {
    FileOpened = "file_opened",
}

export enum HomeGatewayFileKind {
    Markdown = "markdown",
    Other = "other",
    PDF = "pdf",
    Picture = "picture",
    Text = "text",
    Unknown = "unknown",
    Video = "video",
}

export interface HomeGatewayFileShownBy {
    ask_id?:      string;
    entry_id?:    string;
    module?:      string;
    module_data?: string;
    notebook?:    string;
    seed_id?:     string;
    session_id?:  string;
    surface_id?:  string;
    [property: string]: any;
}

export interface HomeGatewayFoundSeed {
    agent?:     string;
    bed_id?:    string;
    closed_at?: string;
    created_at: string;
    id:         string;
    part_of?:   string;
    pulse?:     string;
    reason?:    string;
    status:     HomeGatewaySeedStatus;
    step_slug:  string;
    title:      string;
    [property: string]: any;
}

export enum HomeGatewaySeedStatus {
    Growing = "growing",
    Harvested = "harvested",
    Parked = "parked",
    Planted = "planted",
    Unknown = "unknown",
    Withered = "withered",
}

export interface HomeGatewayGarden {
    event: HomeGatewayGardenEvent;
    ids:   string[];
    [property: string]: any;
}

export enum HomeGatewayGardenEvent {
    Garden = "garden",
}

export interface HomeGatewayGardenSearch {
    after?:     string;
    bed_id?:    string;
    closed?:    boolean;
    cmd:        HomeGatewayGardenSearchCmd;
    first?:     number;
    ids?:       string[];
    no_bed?:    boolean;
    no_plot?:   boolean;
    no_tender?: boolean;
    plot_id?:   string;
    request_id: string;
    search?:    string;
    tender_id?: string;
    worker_of?: string;
    [property: string]: any;
}

export enum HomeGatewayGardenSearchCmd {
    GardenSearch = "garden_search",
}

export interface HomeGatewayGardenSearchResult {
    error?:     string;
    event:      HomeGatewayGardenSearchResultEvent;
    request_id: string;
    seeds:      SeedElement[];
    total:      number;
    [property: string]: any;
}

export enum HomeGatewayGardenSearchResultEvent {
    GardenSearchResult = "garden_search_result",
}

export interface SeedElement {
    agent?:     string;
    bed_id?:    string;
    closed_at?: string;
    created_at: string;
    id:         string;
    part_of?:   string;
    pulse?:     string;
    reason?:    string;
    status:     HomeGatewaySeedStatus;
    step_slug:  string;
    title:      string;
    [property: string]: any;
}

export interface HomeGatewayGardenSeeds {
    event: HomeGatewayGardenSeedsEvent;
    seeds: Seed[];
    [property: string]: any;
}

export enum HomeGatewayGardenSeedsEvent {
    GardenSeeds = "garden_seeds",
}

export interface Seed {
    checks?:          Checks;
    claimed:          boolean;
    id:               string;
    plot_id?:         string;
    progress?:        Progress;
    ready:            boolean;
    reason?:          string;
    slug:             string;
    state_changed_at: Date;
    status:           HomeGatewaySeedStatus;
    tender?:          string;
    title:            string;
    wait?:            Wait;
    waits_for:        string[];
    [property: string]: any;
}

export interface Checks {
    confirmed: number;
    total:     number;
    [property: string]: any;
}

export interface Progress {
    blocked:  number;
    done:     number;
    growing:  number;
    parked:   number;
    ready:    number;
    total:    number;
    withered: number;
    [property: string]: any;
}

export interface Wait {
    check?:          Check;
    conditions:      ConditionElement[];
    deadline:        Date;
    ended?:          Ended;
    note:            string;
    resume_blocked?: string;
    tender_session?: string;
    wakes:           HomeGatewayWaitWakes;
    [property: string]: any;
}

export interface Check {
    reason?: string;
    state:   HomeGatewayWakeCheckState;
    [property: string]: any;
}

export enum HomeGatewayWakeCheckState {
    AtRisk = "at_risk",
    Ok = "ok",
    Unknown = "unknown",
}

export interface ConditionElement {
    kind:   HomeGatewayWaitConditionKind;
    target: string;
    [property: string]: any;
}

export enum HomeGatewayWaitConditionKind {
    PullRequest = "pull_request",
    SeedCloses = "seed_closes",
    Unknown = "unknown",
}

export interface Ended {
    at:      Date;
    cause:   HomeGatewayWaitEndCause;
    detail?: string;
    woke?:   string;
    [property: string]: any;
}

export enum HomeGatewayWaitEndCause {
    Answer = "answer",
    Canceled = "canceled",
    Condition = "condition",
    Deadline = "deadline",
    Message = "message",
    NewTender = "new_tender",
    News = "news",
    SeedClosed = "seed_closed",
    Unknown = "unknown",
    WakeNow = "wake_now",
}

export enum HomeGatewayWaitWakes {
    ClosedSession = "closed_session",
    Member = "member",
    OpenSession = "open_session",
    Unknown = "unknown",
}

export interface HomeGatewayHarnessLogo {
    cmd:        HomeGatewayHarnessLogoCmd;
    hash:       string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayHarnessLogoCmd {
    HarnessLogo = "harness_logo",
}

export interface HomeGatewayHarnessLogoResult {
    error?:      string;
    event:       HomeGatewayHarnessLogoResultEvent;
    hash:        string;
    png_base64?: string;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayHarnessLogoResultEvent {
    HarnessLogoResult = "harness_logo_result",
}

export interface HomeGatewayHello {
    api:       number;
    cmd:       HomeGatewayHelloCmd;
    device_id: string;
    [property: string]: any;
}

export enum HomeGatewayHelloCmd {
    Hello = "hello",
}

export interface HomeGatewayLaunch {
    error?: string;
    step:   string;
    [property: string]: any;
}

export interface HomeGatewayModel {
    default_effort?: string;
    efforts:         string[];
    id:              string;
    more?:           boolean;
    name:            string;
    price?:          string;
    [property: string]: any;
}

export interface HomeGatewayModelGroup {
    detail?:   string;
    models:    ModelElement[];
    name?:     string;
    unusable?: string;
    [property: string]: any;
}

export interface HomeGatewayModule {
    files:       { [key: string]: string };
    local_data?: LocalDatumElement[];
    name:        string;
    screens:     ScreenObject[];
    version:     number;
    [property: string]: any;
}

export interface ScreenObject {
    name:   string;
    place:  string;
    script: string;
    [property: string]: any;
}

export interface HomeGatewayModuleChanged {
    changes: ChangeElement[];
    event:   HomeGatewayModuleChangedEvent;
    gone?:   boolean;
    module:  string;
    reset:   boolean;
    source?: Source;
    [property: string]: any;
}

export enum HomeGatewayModuleChangedEvent {
    ModuleChanged = "module_changed",
}

export interface Source {
    files:       { [key: string]: string };
    local_data?: LocalDatumElement[];
    screens:     ScreenElement[];
    version:     number;
    [property: string]: any;
}

export interface HomeGatewayModuleLocalData {
    in:   HomeGatewayModuleDataIn;
    name: string;
    [property: string]: any;
}

export interface HomeGatewayModuleResult {
    confirm?:   Confirm;
    event:      HomeGatewayModuleResultEvent;
    opens?:     Opens;
    outcome?:   HomeGatewayActionOutcome;
    reason?:    string;
    request_id: string;
    result?:    any;
    [property: string]: any;
}

export interface Confirm {
    lead:  string;
    title: string;
    yes:   string;
    [property: string]: any;
}

export enum HomeGatewayModuleResultEvent {
    ModuleResult = "module_result",
}

export interface Opens {
    session?: string;
    url?:     string;
    [property: string]: any;
}

export enum HomeGatewayActionOutcome {
    Ok = "ok",
    Refused = "refused",
    Unknown = "unknown",
}

export interface HomeGatewayModuleRun {
    args:        { [key: string]: any };
    cmd:         HomeGatewayModuleRunCmd;
    command:     string;
    confirmed?:  boolean;
    module:      string;
    request_id:  string;
    run_id:      string;
    unprompted?: boolean;
    [property: string]: any;
}

export enum HomeGatewayModuleRunCmd {
    ModuleRun = "module_run",
}

export interface HomeGatewayModuleScreen {
    name:   string;
    place:  string;
    script: string;
    [property: string]: any;
}

export interface HomeGatewayModuleSources {
    event:   HomeGatewayModuleSourcesEvent;
    modules: ModuleElement[];
    [property: string]: any;
}

export enum HomeGatewayModuleSourcesEvent {
    ModuleSources = "module_sources",
}

export interface ModuleElement {
    files:       { [key: string]: string };
    local_data?: LocalDatumElement[];
    name:        string;
    screens:     ScreenObject[];
    version:     number;
    [property: string]: any;
}

export interface HomeGatewayModuleWrite {
    cmd:        HomeGatewayModuleWriteCmd;
    module:     string;
    path:       string[];
    request_id: string;
    value?:     any;
    [property: string]: any;
}

export enum HomeGatewayModuleWriteCmd {
    ModuleWrite = "module_write",
}

export interface HomeGatewayNeedsYou {
    asks?:     string[];
    priority?: boolean;
    settles?:  boolean;
    since:     Date;
    [property: string]: any;
}

export interface HomeGatewayNotebookEntry {
    changed_at?: Date;
    is_folder:   boolean;
    path:        string;
    title?:      string;
    [property: string]: any;
}

export interface HomeGatewayNotebookFolder {
    cmd:        HomeGatewayNotebookFolderCmd;
    folder:     string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayNotebookFolderCmd {
    NotebookFolder = "notebook_folder",
}

export interface HomeGatewayNotebookNotes {
    cmd:        HomeGatewayNotebookNotesCmd;
    request_id: string;
    words:      string;
    [property: string]: any;
}

export enum HomeGatewayNotebookNotesCmd {
    NotebookNotes = "notebook_notes",
}

export interface HomeGatewayNotebookResult {
    entries:    EntryElement[];
    error?:     string;
    event:      HomeGatewayNotebookResultEvent;
    more:       boolean;
    request_id: string;
    [property: string]: any;
}

export interface EntryElement {
    changed_at?: Date;
    is_folder:   boolean;
    path:        string;
    title?:      string;
    [property: string]: any;
}

export enum HomeGatewayNotebookResultEvent {
    NotebookResult = "notebook_result",
}

export interface HomeGatewayPairingRevoke {
    cmd:        HomeGatewayPairingRevokeCmd;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayPairingRevokeCmd {
    PairingRevoke = "pairing_revoke",
}

export interface HomeGatewayPairingRevokeResult {
    error?:     string;
    event:      HomeGatewayPairingRevokeResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayPairingRevokeResultEvent {
    PairingRevokeResult = "pairing_revoke_result",
}

export interface HomeGatewayPing {
    cmd: HomeGatewayPingCmd;
    [property: string]: any;
}

export enum HomeGatewayPingCmd {
    Ping = "ping",
}

export interface HomeGatewayPlan {
    note?:    string;
    seed_id?: string;
    [property: string]: any;
}

export interface HomeGatewayPlanGet {
    cmd:        HomeGatewayPlanGetCmd;
    plan:       Plan;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayPlanGetCmd {
    PlanGet = "plan_get",
}

export interface Plan {
    note?:    string;
    seed_id?: string;
    [property: string]: any;
}

export interface HomeGatewayPlanMark {
    id:    string;
    kind:  HomeGatewayPlanMarkKind;
    line:  number;
    quote: string;
    text:  string;
    [property: string]: any;
}

export enum HomeGatewayPlanMarkKind {
    Change = "change",
    Question = "question",
    Remove = "remove",
    Unknown = "unknown",
}

export interface HomeGatewayPlanRead {
    error?:       string;
    event:        HomeGatewayPlanReadEvent;
    goes_to:      string;
    no_receiver?: string;
    request_id:   string;
    review?:      Review;
    text:         string;
    title:        string;
    [property: string]: any;
}

export enum HomeGatewayPlanReadEvent {
    PlanRead = "plan_read",
}

export interface Review {
    marks:   MarkElement[];
    sent_at: Date;
    text:    string;
    [property: string]: any;
}

export interface MarkElement {
    answer?:    string;
    mark:       Mark;
    needs_user: boolean;
    [property: string]: any;
}

export interface Mark {
    id:    string;
    kind:  HomeGatewayPlanMarkKind;
    line:  number;
    quote: string;
    text:  string;
    [property: string]: any;
}

export interface HomeGatewayPlanReview {
    marks:   MarkElement[];
    sent_at: Date;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewayPlanReviewChanged {
    event: HomeGatewayPlanReviewChangedEvent;
    plan:  Plan;
    [property: string]: any;
}

export enum HomeGatewayPlanReviewChangedEvent {
    PlanReviewChanged = "plan_review_changed",
}

export interface HomeGatewayPlanReviewSend {
    cmd:        HomeGatewayPlanReviewSendCmd;
    id:         string;
    marks:      Mark[];
    plan:       Plan;
    request_id: string;
    settles:    string[];
    text:       string;
    [property: string]: any;
}

export enum HomeGatewayPlanReviewSendCmd {
    PlanReviewSend = "plan_review_send",
}

export interface HomeGatewayPlanReviewSendResult {
    error?:     string;
    event:      HomeGatewayPlanReviewSendResultEvent;
    request_id: string;
    sent_to:    string;
    [property: string]: any;
}

export enum HomeGatewayPlanReviewSendResultEvent {
    PlanReviewSendResult = "plan_review_send_result",
}

export interface HomeGatewayPlotProgress {
    blocked:  number;
    done:     number;
    growing:  number;
    parked:   number;
    ready:    number;
    total:    number;
    withered: number;
    [property: string]: any;
}

export interface HomeGatewayPointFiles {
    added:    number;
    changes:  number;
    left_out: number;
    removed:  number;
    [property: string]: any;
}

export interface HomeGatewayPong {
    event: HomeGatewayPongEvent;
    [property: string]: any;
}

export enum HomeGatewayPongEvent {
    Pong = "pong",
}

export interface HomeGatewayProfile {
    id:   string;
    name: string;
    [property: string]: any;
}

export interface HomeGatewayPushBell {
    level:  HomeGatewayPushLevel;
    scope:  HomeGatewayPushBellScope;
    until?: Date;
    [property: string]: any;
}

export enum HomeGatewayPushLevel {
    All = "all",
    Attention = "attention",
    None = "none",
    Unknown = "unknown",
}

export enum HomeGatewayPushBellScope {
    Phone = "phone",
    Session = "session",
    Unknown = "unknown",
}

export interface HomeGatewayPushBellClear {
    cmd:        HomeGatewayPushBellClearCmd;
    request_id: string;
    scope:      HomeGatewayPushBellScope;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayPushBellClearCmd {
    PushBellClear = "push_bell_clear",
}

export interface HomeGatewayPushBellClearResult {
    error?:     string;
    event:      HomeGatewayPushBellClearResultEvent;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayPushBellClearResultEvent {
    PushBellClearResult = "push_bell_clear_result",
}

export interface HomeGatewayPushBellSet {
    cmd:        HomeGatewayPushBellSetCmd;
    level:      HomeGatewayPushLevel;
    request_id: string;
    scope:      HomeGatewayPushBellScope;
    session_id: string;
    until?:     Date;
    [property: string]: any;
}

export enum HomeGatewayPushBellSetCmd {
    PushBellSet = "push_bell_set",
}

export interface HomeGatewayPushBellSetResult {
    error?:     string;
    event:      HomeGatewayPushBellSetResultEvent;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewayPushBellSetResultEvent {
    PushBellSetResult = "push_bell_set_result",
}

export interface HomeGatewayPushKey {
    id:  string;
    key: string;
    [property: string]: any;
}

export interface HomeGatewayPushPrefs {
    default_level: HomeGatewayPushLevel;
    paused?:       boolean;
    paused_until?: Date;
    rules?:        Rules;
    [property: string]: any;
}

export interface Rules {
    asks_always: boolean;
    notify:      HomeGatewayPushNotify;
    roles:       string[];
    [property: string]: any;
}

export enum HomeGatewayPushNotify {
    All = "all",
    None = "none",
    Roles = "roles",
    Unknown = "unknown",
}

export interface HomeGatewayPushPrefsEvent {
    event:      HomeGatewayPushPrefsEventEvent;
    push_prefs: PushPrefs;
    [property: string]: any;
}

export enum HomeGatewayPushPrefsEventEvent {
    PushPrefs = "push_prefs",
}

export interface PushPrefs {
    default_level: HomeGatewayPushLevel;
    paused?:       boolean;
    paused_until?: Date;
    rules?:        Rules;
    [property: string]: any;
}

export interface HomeGatewayPushPrefsSet {
    cmd:            HomeGatewayPushPrefsSetCmd;
    default_level?: HomeGatewayPushLevel;
    paused?:        boolean;
    paused_until?:  Date;
    request_id:     string;
    rules?:         Rules;
    [property: string]: any;
}

export enum HomeGatewayPushPrefsSetCmd {
    PushPrefsSet = "push_prefs_set",
}

export interface HomeGatewayPushPrefsSetResult {
    error?:     string;
    event:      HomeGatewayPushPrefsSetResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayPushPrefsSetResultEvent {
    PushPrefsSetResult = "push_prefs_set_result",
}

export interface HomeGatewayPushRules {
    asks_always: boolean;
    notify:      HomeGatewayPushNotify;
    roles:       string[];
    [property: string]: any;
}

export interface HomeGatewayQueueFoldSet {
    cmd:        HomeGatewayQueueFoldSetCmd;
    fold:       boolean;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayQueueFoldSetCmd {
    QueueFoldSet = "queue_fold_set",
}

export interface HomeGatewayQueueFoldSetResult {
    error?:     string;
    event:      HomeGatewayQueueFoldSetResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayQueueFoldSetResultEvent {
    QueueFoldSetResult = "queue_fold_set_result",
}

export interface HomeGatewayQueueOrder {
    places:   PlaceElement[];
    revision: number;
    [property: string]: any;
}

export interface PlaceElement {
    ask_id?:     string;
    next?:       number;
    session_id?: string;
    [property: string]: any;
}

export interface HomeGatewayQueuePlace {
    ask_id?:     string;
    next?:       number;
    session_id?: string;
    [property: string]: any;
}

export interface HomeGatewayRefused {
    event:   HomeGatewayRefusedEvent;
    message: string;
    [property: string]: any;
}

export enum HomeGatewayRefusedEvent {
    Refused = "refused",
}

export interface HomeGatewayResolvedRef {
    ref:        string;
    session_id: string;
    [property: string]: any;
}

export interface HomeGatewayResolvedSlug {
    seed_id: string;
    slug:    string;
    [property: string]: any;
}

export interface HomeGatewaySeed {
    checks?:          Checks;
    claimed:          boolean;
    id:               string;
    plot_id?:         string;
    progress?:        Progress;
    ready:            boolean;
    reason?:          string;
    slug:             string;
    state_changed_at: Date;
    status:           HomeGatewaySeedStatus;
    tender?:          string;
    title:            string;
    wait?:            Wait;
    waits_for:        string[];
    [property: string]: any;
}

export interface HomeGatewaySeedBlockToggle {
    block_id:        string;
    body_doc_sha256: string;
    checked:         boolean;
    cmd:             HomeGatewaySeedBlockToggleCmd;
    request_id:      string;
    seed_id:         string;
    [property: string]: any;
}

export enum HomeGatewaySeedBlockToggleCmd {
    SeedBlockToggle = "seed_block_toggle",
}

export interface HomeGatewaySeedBodyChunk {
    body_sha256: string;
    data_base64: string;
    event:       HomeGatewaySeedBodyChunkEvent;
    offset:      number;
    request_id:  string;
    seed_id:     string;
    size:        number;
    [property: string]: any;
}

export enum HomeGatewaySeedBodyChunkEvent {
    SeedBodyChunk = "seed_body_chunk",
}

export interface HomeGatewaySeedBodyGet {
    body_sha256?: string;
    cmd:          HomeGatewaySeedBodyGetCmd;
    format?:      HomeGatewaySeedBodyFormat;
    offset:       number;
    request_id:   string;
    seed_id:      string;
    [property: string]: any;
}

export enum HomeGatewaySeedBodyGetCmd {
    SeedBodyGet = "seed_body_get",
}

export enum HomeGatewaySeedBodyFormat {
    Attndoc = "attndoc",
    Markdown = "markdown",
    Unknown = "unknown",
}

export interface HomeGatewaySeedBodyMismatch {
    body_sha256: string;
    event:       HomeGatewaySeedBodyMismatchEvent;
    request_id:  string;
    seed_id:     string;
    size:        number;
    [property: string]: any;
}

export enum HomeGatewaySeedBodyMismatchEvent {
    SeedBodyMismatch = "seed_body_mismatch",
}

export interface HomeGatewaySeedChanged {
    event:   HomeGatewaySeedChangedEvent;
    seed_id: string;
    [property: string]: any;
}

export enum HomeGatewaySeedChangedEvent {
    SeedChanged = "seed_changed",
}

export interface HomeGatewaySeedCheck {
    from?: string;
    id:    string;
    state: HomeGatewayCheckState;
    text:  string;
    [property: string]: any;
}

export enum HomeGatewayCheckState {
    Confirmed = "confirmed",
    Open = "open",
    Rejected = "rejected",
    Reported = "reported",
    Unknown = "unknown",
}

export interface HomeGatewaySeedDetail {
    body:                      string;
    body_doc_json?:            string;
    body_doc_sha256?:          string;
    body_doc_too_large_bytes?: number;
    body_sha256?:              string;
    body_too_large_bytes?:     number;
    checks:                    CheckElement[];
    children:                  Seed[];
    event:                     HomeGatewaySeedDetailEvent;
    log:                       LogElement[];
    log_total:                 number;
    max_frame_bytes?:          number;
    request_id:                string;
    seed:                      Seed;
    [property: string]: any;
}

export interface CheckElement {
    from?: string;
    id:    string;
    state: HomeGatewayCheckState;
    text:  string;
    [property: string]: any;
}

export enum HomeGatewaySeedDetailEvent {
    SeedDetail = "seed_detail",
}

export interface LogElement {
    author:     string;
    body:       string;
    created_at: Date;
    id:         string;
    kind:       string;
    [property: string]: any;
}

export interface HomeGatewaySeedError {
    event:      HomeGatewaySeedErrorEvent;
    message:    string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySeedErrorEvent {
    SeedError = "seed_error",
}

export interface HomeGatewaySeedGet {
    cmd:        HomeGatewaySeedGetCmd;
    request_id: string;
    seed_id:    string;
    [property: string]: any;
}

export enum HomeGatewaySeedGetCmd {
    SeedGet = "seed_get",
}

export interface HomeGatewaySeedLogEntry {
    author:     string;
    body:       string;
    created_at: Date;
    id:         string;
    kind:       string;
    [property: string]: any;
}

export interface HomeGatewaySeedLookup {
    cmd:        HomeGatewaySeedLookupCmd;
    ids:        string[];
    request_id: string;
    slugs?:     string[];
    [property: string]: any;
}

export enum HomeGatewaySeedLookupCmd {
    SeedLookup = "seed_lookup",
}

export interface HomeGatewaySeedLookupResult {
    error?:          string;
    event:           HomeGatewaySeedLookupResultEvent;
    request_id:      string;
    resolved_slugs?: ResolvedSlugElement[];
    seeds:           Seed[];
    [property: string]: any;
}

export enum HomeGatewaySeedLookupResultEvent {
    SeedLookupResult = "seed_lookup_result",
}

export interface ResolvedSlugElement {
    seed_id: string;
    slug:    string;
    [property: string]: any;
}

export interface HomeGatewaySeedMention {
    seed_id: string;
    text:    string;
    [property: string]: any;
}

export interface HomeGatewaySeedMove {
    cmd:        HomeGatewaySeedMoveCmd;
    request_id: string;
    seed_id:    string;
    text:       string;
    verb:       HomeGatewaySeedVerb;
    [property: string]: any;
}

export enum HomeGatewaySeedMoveCmd {
    SeedMove = "seed_move",
}

export enum HomeGatewaySeedVerb {
    Harvest = "harvest",
    Park = "park",
    Replant = "replant",
    Unknown = "unknown",
    Wither = "wither",
}

export interface HomeGatewaySeedNoteCommand {
    body:       string;
    cmd:        HomeGatewaySeedNoteCommandCmd;
    request_id: string;
    seed_id:    string;
    [property: string]: any;
}

export enum HomeGatewaySeedNoteCommandCmd {
    SeedNote = "seed_note",
}

export interface HomeGatewaySeedResult {
    body_doc_sha256?: string;
    error?:           string;
    event:            HomeGatewaySeedResultEvent;
    request_id:       string;
    seed_id:          string;
    [property: string]: any;
}

export enum HomeGatewaySeedResultEvent {
    SeedResult = "seed_result",
}

export interface HomeGatewaySeedWait {
    check?:          Check;
    conditions:      ConditionElement[];
    deadline:        Date;
    ended?:          Ended;
    note:            string;
    resume_blocked?: string;
    tender_session?: string;
    wakes:           HomeGatewayWaitWakes;
    [property: string]: any;
}

export interface HomeGatewaySeedWaitEndCommand {
    action:     HomeGatewaySeedWaitAction;
    cmd:        HomeGatewaySeedWaitEndCommandCmd;
    request_id: string;
    seed_id:    string;
    [property: string]: any;
}

export enum HomeGatewaySeedWaitAction {
    Cancel = "cancel",
    Unknown = "unknown",
    WakeNow = "wake_now",
}

export enum HomeGatewaySeedWaitEndCommandCmd {
    SeedWaitEnd = "seed_wait_end",
}

export interface HomeGatewaySentPlanMark {
    answer?:    string;
    mark:       Mark;
    needs_user: boolean;
    [property: string]: any;
}

export interface HomeGatewaySession {
    agent:                  string;
    agent_logo?:            string;
    agent_name?:            string;
    bot?:                   string;
    chief?:                 boolean;
    closed_dispatchers?:    ClosedDispatcherElement[];
    crew_member?:           string;
    crew_member_icon?:      string;
    crew_member_icon_png?:  string;
    crew_member_name?:      string;
    delegation_role?:       DelegationRole;
    description?:           string;
    dispatcher_session_id?: string;
    failure?:               HomeGatewayChatFailureKind;
    host?:                  string;
    id:                     string;
    kind?:                  HomeGatewaySessionKind;
    last_line?:             string;
    last_line_at?:          Date;
    launch?:                Launch;
    needs_you?:             NeedsYou;
    offline:                boolean;
    pick_failure?:          HomeGatewayChatFailureKind;
    push_bell?:             PushBell;
    running?:               number;
    scroll_to_bottom?:      string;
    state:                  HomeGatewaySessionState;
    terminal_id?:           string;
    title:                  string;
    turn_owed?:             boolean;
    unread?:                number;
    waiting_since?:         Date;
    worker_of?:             string;
    [property: string]: any;
}

export interface ClosedDispatcherElement {
    agent:                  string;
    delegation_role?:       DelegationRole;
    dispatcher_session_id?: string;
    id:                     string;
    title:                  string;
    [property: string]: any;
}

export enum HomeGatewaySessionKind {
    Chat = "chat",
    Terminal = "terminal",
    Unknown = "unknown",
}

export interface Launch {
    error?: string;
    step:   string;
    [property: string]: any;
}

export interface NeedsYou {
    asks?:     string[];
    priority?: boolean;
    settles?:  boolean;
    since:     Date;
    [property: string]: any;
}

export interface PushBell {
    level:  HomeGatewayPushLevel;
    scope:  HomeGatewayPushBellScope;
    until?: Date;
    [property: string]: any;
}

export enum HomeGatewaySessionState {
    Idle = "idle",
    Launching = "launching",
    NeedsApproval = "needs_approval",
    Recoverable = "recoverable",
    Scheduled = "scheduled",
    Unknown = "unknown",
    Waiting = "waiting",
    Working = "working",
}

export interface HomeGatewaySessionClose {
    cmd:        HomeGatewaySessionCloseCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionCloseCmd {
    SessionClose = "session_close",
}

export interface HomeGatewaySessionCloseResult {
    error?:     string;
    event:      HomeGatewaySessionCloseResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionCloseResultEvent {
    SessionCloseResult = "session_close_result",
}

export interface HomeGatewaySessionFile {
    at:   Date;
    how:  HomeGatewaySessionFileUse;
    path: string;
    [property: string]: any;
}

export enum HomeGatewaySessionFileUse {
    Edited = "edited",
    Named = "named",
    Shown = "shown",
    Unknown = "unknown",
}

export interface HomeGatewaySessionFiles {
    cmd:        HomeGatewaySessionFilesCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionFilesCmd {
    SessionFiles = "session_files",
}

export interface HomeGatewaySessionFilesResult {
    error?:     string;
    event:      HomeGatewaySessionFilesResultEvent;
    files:      FileElement[];
    folder:     string;
    more:       boolean;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionFilesResultEvent {
    SessionFilesResult = "session_files_result",
}

export interface FileElement {
    at:   Date;
    how:  HomeGatewaySessionFileUse;
    path: string;
    [property: string]: any;
}

export interface HomeGatewaySessionReopen {
    cmd:        HomeGatewaySessionReopenCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionReopenCmd {
    SessionReopen = "session_reopen",
}

export interface HomeGatewaySessionReopenResult {
    error?:     string;
    event:      HomeGatewaySessionReopenResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionReopenResultEvent {
    SessionReopenResult = "session_reopen_result",
}

export interface HomeGatewaySessionSettle {
    cmd:        HomeGatewaySessionSettleCmd;
    request_id: string;
    session_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionSettleCmd {
    SessionSettle = "session_settle",
}

export interface HomeGatewaySessionSettleResult {
    error?:     string;
    event:      HomeGatewaySessionSettleResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionSettleResultEvent {
    SessionSettleResult = "session_settle_result",
}

export interface HomeGatewaySessions {
    board?:                 boolean;
    crew_between_sessions?: CrewBetweenSessionElement[];
    event:                  HomeGatewaySessionsEvent;
    for_bots?:              ForBotElement[];
    queue_fold?:            boolean;
    queue_holds_asks?:      boolean;
    queue_order?:           QueueOrder;
    sessions:               ForBotElement[];
    [property: string]: any;
}

export interface CrewBetweenSessionElement {
    chief?:                boolean;
    crew_member:           string;
    crew_member_icon?:     string;
    crew_member_icon_png?: string;
    crew_member_name:      string;
    [property: string]: any;
}

export enum HomeGatewaySessionsEvent {
    Sessions = "sessions",
}

export interface ForBotElement {
    agent:                  string;
    agent_logo?:            string;
    agent_name?:            string;
    bot?:                   string;
    chief?:                 boolean;
    closed_dispatchers?:    ClosedDispatcherElement[];
    crew_member?:           string;
    crew_member_icon?:      string;
    crew_member_icon_png?:  string;
    crew_member_name?:      string;
    delegation_role?:       DelegationRole;
    description?:           string;
    dispatcher_session_id?: string;
    failure?:               HomeGatewayChatFailureKind;
    host?:                  string;
    id:                     string;
    kind?:                  HomeGatewaySessionKind;
    last_line?:             string;
    last_line_at?:          Date;
    launch?:                Launch;
    needs_you?:             NeedsYou;
    offline:                boolean;
    pick_failure?:          HomeGatewayChatFailureKind;
    push_bell?:             PushBell;
    running?:               number;
    scroll_to_bottom?:      string;
    state:                  HomeGatewaySessionState;
    terminal_id?:           string;
    title:                  string;
    turn_owed?:             boolean;
    unread?:                number;
    waiting_since?:         Date;
    worker_of?:             string;
    [property: string]: any;
}

export interface QueueOrder {
    places:   PlaceElement[];
    revision: number;
    [property: string]: any;
}

export interface HomeGatewaySessionsClosed {
    cmd:        HomeGatewaySessionsClosedCmd;
    ids:        string[];
    refs?:      string[];
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySessionsClosedCmd {
    SessionsClosed = "sessions_closed",
}

export interface HomeGatewaySessionsClosedResult {
    closed:     string[];
    error?:     string;
    event:      HomeGatewaySessionsClosedResultEvent;
    logos?:     LogoElement[];
    request_id: string;
    resolved?:  ResolvedElement[];
    workers?:   WorkerElement[];
    [property: string]: any;
}

export enum HomeGatewaySessionsClosedResultEvent {
    SessionsClosedResult = "sessions_closed_result",
}

export interface LogoElement {
    agent_logo: string;
    id:         string;
    [property: string]: any;
}

export interface ResolvedElement {
    ref:        string;
    session_id: string;
    [property: string]: any;
}

export interface WorkerElement {
    id:          string;
    worker_seed: string;
    [property: string]: any;
}

export interface HomeGatewayShareDiscard {
    cmd:        HomeGatewayShareDiscardCmd;
    file_ids:   string[];
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayShareDiscardCmd {
    ShareDiscard = "share_discard",
}

export interface HomeGatewayShareDiscardResult {
    error?:     string;
    event:      HomeGatewayShareDiscardResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayShareDiscardResultEvent {
    ShareDiscardResult = "share_discard_result",
}

export interface HomeGatewayShareFile {
    cmd:         HomeGatewayShareFileCmd;
    data_base64: string;
    file_id:     string;
    is_last:     boolean;
    name:        string;
    offset:      number;
    request_id:  string;
    share_id:    string;
    [property: string]: any;
}

export enum HomeGatewayShareFileCmd {
    ShareFile = "share_file",
}

export interface HomeGatewayShareFileResult {
    error?:      string;
    event:       HomeGatewayShareFileResultEvent;
    next_offset: number;
    request_id:  string;
    [property: string]: any;
}

export enum HomeGatewayShareFileResultEvent {
    ShareFileResult = "share_file_result",
}

export interface HomeGatewayShareSend {
    cmd:          HomeGatewayShareSendCmd;
    crew_member?: string;
    file_ids:     string[];
    module?:      string;
    request_id:   string;
    session_id?:  string;
    share_id:     string;
    text:         string;
    [property: string]: any;
}

export enum HomeGatewayShareSendCmd {
    ShareSend = "share_send",
}

export interface HomeGatewayShareSendResult {
    error?:     string;
    event:      HomeGatewayShareSendResultEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayShareSendResultEvent {
    ShareSendResult = "share_send_result",
}

export interface HomeGatewaySurfaceAction {
    action:     string;
    args:       { [key: string]: any };
    cmd:        HomeGatewaySurfaceActionCmd;
    node_id:    string;
    request_id: string;
    run_id:     string;
    surface:    string;
    [property: string]: any;
}

export enum HomeGatewaySurfaceActionCmd {
    SurfaceAction = "surface_action",
}

export interface HomeGatewaySurfaceActionResult {
    error?:     string;
    event:      HomeGatewaySurfaceActionResultEvent;
    outcome?:   HomeGatewayActionOutcome;
    reason?:    string;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewaySurfaceActionResultEvent {
    SurfaceActionResult = "surface_action_result",
}

export interface HomeGatewaySurfaceChanged {
    closed?:          boolean;
    event:            HomeGatewaySurfaceChangedEvent;
    nodes?:           { [key: string]: any };
    off?:             boolean;
    surface:          string;
    title?:           string;
    too_large_bytes?: number;
    [property: string]: any;
}

export enum HomeGatewaySurfaceChangedEvent {
    SurfaceChanged = "surface_changed",
}

export interface HomeGatewaySurfaceClose {
    cmd:     HomeGatewaySurfaceCloseCmd;
    surface: string;
    [property: string]: any;
}

export enum HomeGatewaySurfaceCloseCmd {
    SurfaceClose = "surface_close",
}

export interface HomeGatewaySurfaceOpen {
    cmd:     HomeGatewaySurfaceOpenCmd;
    surface: string;
    [property: string]: any;
}

export enum HomeGatewaySurfaceOpenCmd {
    SurfaceOpen = "surface_open",
}

export interface HomeGatewayUnserved {
    cmd:        string;
    event:      HomeGatewayUnservedEvent;
    request_id: string;
    [property: string]: any;
}

export enum HomeGatewayUnservedEvent {
    Unserved = "unserved",
}

export interface HomeGatewayWaitCondition {
    kind:   HomeGatewayWaitConditionKind;
    target: string;
    [property: string]: any;
}

export interface HomeGatewayWaitEnd {
    at:      Date;
    cause:   HomeGatewayWaitEndCause;
    detail?: string;
    woke?:   string;
    [property: string]: any;
}

export interface HomeGatewayWakeCheck {
    reason?: string;
    state:   HomeGatewayWakeCheckState;
    [property: string]: any;
}

export interface HomeGatewayWelcome {
    api:         number;
    event:       HomeGatewayWelcomeEvent;
    home_name:   string;
    profile:     Profile;
    push_key?:   PushKey;
    push_prefs?: PushPrefs;
    [property: string]: any;
}

export enum HomeGatewayWelcomeEvent {
    Welcome = "welcome",
}

export interface Profile {
    id:   string;
    name: string;
    [property: string]: any;
}

export interface PushKey {
    id:  string;
    key: string;
    [property: string]: any;
}

export interface SubmitPrompt {
    after_turn?:    boolean;
    back_to?:       number;
    cmd:            SubmitPromptCmd;
    note?:          string;
    pictures?:      string[];
    place?:         number;
    request_id:     string;
    restore_files?: boolean;
    session_id:     string;
    text:           string;
    [property: string]: any;
}

export enum SubmitPromptCmd {
    SubmitPrompt = "submit_prompt",
}

export interface SubmitResult {
    delivered:  boolean;
    event:      SubmitResultEvent;
    failure?:   Failure;
    message?:   string;
    request_id: string;
    [property: string]: any;
}

export enum SubmitResultEvent {
    SubmitResult = "submit_result",
}

export interface TerminalAttach {
    cmd:         TerminalAttachCmd;
    cols:        number;
    credit:      number;
    rows:        number;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalAttachCmd {
    TerminalAttach = "terminal_attach",
}

export interface TerminalCredit {
    bytes:       number;
    cmd:         TerminalCreditCmd;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalCreditCmd {
    TerminalCredit = "terminal_credit",
}

export interface TerminalDetach {
    cmd:         TerminalDetachCmd;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalDetachCmd {
    TerminalDetach = "terminal_detach",
}

export interface TerminalEnded {
    event:       TerminalEndedEvent;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalEndedEvent {
    TerminalEnded = "terminal_ended",
}

export interface TerminalError {
    event:       TerminalErrorEvent;
    message:     string;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalErrorEvent {
    TerminalError = "terminal_error",
}

export interface TerminalFocus {
    cmd:         TerminalFocusCmd;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalFocusCmd {
    TerminalFocus = "terminal_focus",
}

export interface TerminalInput {
    cmd:         TerminalInputCmd;
    data:        string;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalInputCmd {
    TerminalInput = "terminal_input",
}

export interface TerminalResize {
    cmd:         TerminalResizeCmd;
    cols:        number;
    rows:        number;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalResizeCmd {
    TerminalResize = "terminal_resize",
}

export interface TerminalResized {
    cols:        number;
    event:       TerminalResizedEvent;
    rows:        number;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalResizedEvent {
    TerminalResized = "terminal_resized",
}

export interface TerminalScreen {
    ansi:        string;
    cols:        number;
    event:       TerminalScreenEvent;
    rows:        number;
    seq:         number;
    terminal_id: string;
    [property: string]: any;
}

export enum TerminalScreenEvent {
    TerminalScreen = "terminal_screen",
}

// Converts JSON strings to/from your types
// and asserts the results of JSON.parse at runtime
export class Convert {
    public static toHomeGatewayActionOutcome(json: string): HomeGatewayActionOutcome {
        return cast(JSON.parse(json), r("HomeGatewayActionOutcome"));
    }

    public static homeGatewayActionOutcomeToJson(value: HomeGatewayActionOutcome): string {
        return JSON.stringify(uncast(value, r("HomeGatewayActionOutcome")), null, 2);
    }

    public static toHomeGatewayApprovalRule(json: string): HomeGatewayApprovalRule {
        return cast(JSON.parse(json), r("HomeGatewayApprovalRule"));
    }

    public static homeGatewayApprovalRuleToJson(value: HomeGatewayApprovalRule): string {
        return JSON.stringify(uncast(value, r("HomeGatewayApprovalRule")), null, 2);
    }

    public static toHomeGatewayApprovalRuleRevoke(json: string): HomeGatewayApprovalRuleRevoke {
        return cast(JSON.parse(json), r("HomeGatewayApprovalRuleRevoke"));
    }

    public static homeGatewayApprovalRuleRevokeToJson(value: HomeGatewayApprovalRuleRevoke): string {
        return JSON.stringify(uncast(value, r("HomeGatewayApprovalRuleRevoke")), null, 2);
    }

    public static toHomeGatewayApprovalRuleScope(json: string): HomeGatewayApprovalRuleScope {
        return cast(JSON.parse(json), r("HomeGatewayApprovalRuleScope"));
    }

    public static homeGatewayApprovalRuleScopeToJson(value: HomeGatewayApprovalRuleScope): string {
        return JSON.stringify(uncast(value, r("HomeGatewayApprovalRuleScope")), null, 2);
    }

    public static toHomeGatewayApprovalRules(json: string): HomeGatewayApprovalRules {
        return cast(JSON.parse(json), r("HomeGatewayApprovalRules"));
    }

    public static homeGatewayApprovalRulesToJson(value: HomeGatewayApprovalRules): string {
        return JSON.stringify(uncast(value, r("HomeGatewayApprovalRules")), null, 2);
    }

    public static toHomeGatewayArtifactBox(json: string): HomeGatewayArtifactBox {
        return cast(JSON.parse(json), r("HomeGatewayArtifactBox"));
    }

    public static homeGatewayArtifactBoxToJson(value: HomeGatewayArtifactBox): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactBox")), null, 2);
    }

    public static toHomeGatewayArtifactChanged(json: string): HomeGatewayArtifactChanged {
        return cast(JSON.parse(json), r("HomeGatewayArtifactChanged"));
    }

    public static homeGatewayArtifactChangedToJson(value: HomeGatewayArtifactChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactChanged")), null, 2);
    }

    public static toHomeGatewayArtifactChunk(json: string): HomeGatewayArtifactChunk {
        return cast(JSON.parse(json), r("HomeGatewayArtifactChunk"));
    }

    public static homeGatewayArtifactChunkToJson(value: HomeGatewayArtifactChunk): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactChunk")), null, 2);
    }

    public static toHomeGatewayArtifactClose(json: string): HomeGatewayArtifactClose {
        return cast(JSON.parse(json), r("HomeGatewayArtifactClose"));
    }

    public static homeGatewayArtifactCloseToJson(value: HomeGatewayArtifactClose): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactClose")), null, 2);
    }

    public static toHomeGatewayArtifactComment(json: string): HomeGatewayArtifactComment {
        return cast(JSON.parse(json), r("HomeGatewayArtifactComment"));
    }

    public static homeGatewayArtifactCommentToJson(value: HomeGatewayArtifactComment): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactComment")), null, 2);
    }

    public static toHomeGatewayArtifactCommentCommand(json: string): HomeGatewayArtifactCommentCommand {
        return cast(JSON.parse(json), r("HomeGatewayArtifactCommentCommand"));
    }

    public static homeGatewayArtifactCommentCommandToJson(value: HomeGatewayArtifactCommentCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactCommentCommand")), null, 2);
    }

    public static toHomeGatewayArtifactCommentResult(json: string): HomeGatewayArtifactCommentResult {
        return cast(JSON.parse(json), r("HomeGatewayArtifactCommentResult"));
    }

    public static homeGatewayArtifactCommentResultToJson(value: HomeGatewayArtifactCommentResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactCommentResult")), null, 2);
    }

    public static toHomeGatewayArtifactError(json: string): HomeGatewayArtifactError {
        return cast(JSON.parse(json), r("HomeGatewayArtifactError"));
    }

    public static homeGatewayArtifactErrorToJson(value: HomeGatewayArtifactError): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactError")), null, 2);
    }

    public static toHomeGatewayArtifactGet(json: string): HomeGatewayArtifactGet {
        return cast(JSON.parse(json), r("HomeGatewayArtifactGet"));
    }

    public static homeGatewayArtifactGetToJson(value: HomeGatewayArtifactGet): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactGet")), null, 2);
    }

    public static toHomeGatewayArtifactOpen(json: string): HomeGatewayArtifactOpen {
        return cast(JSON.parse(json), r("HomeGatewayArtifactOpen"));
    }

    public static homeGatewayArtifactOpenToJson(value: HomeGatewayArtifactOpen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactOpen")), null, 2);
    }

    public static toHomeGatewayArtifactWindow(json: string): HomeGatewayArtifactWindow {
        return cast(JSON.parse(json), r("HomeGatewayArtifactWindow"));
    }

    public static homeGatewayArtifactWindowToJson(value: HomeGatewayArtifactWindow): string {
        return JSON.stringify(uncast(value, r("HomeGatewayArtifactWindow")), null, 2);
    }

    public static toHomeGatewayAsk(json: string): HomeGatewayAsk {
        return cast(JSON.parse(json), r("HomeGatewayAsk"));
    }

    public static homeGatewayAskToJson(value: HomeGatewayAsk): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAsk")), null, 2);
    }

    public static toHomeGatewayAskAnswer(json: string): HomeGatewayAskAnswer {
        return cast(JSON.parse(json), r("HomeGatewayAskAnswer"));
    }

    public static homeGatewayAskAnswerToJson(value: HomeGatewayAskAnswer): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskAnswer")), null, 2);
    }

    public static toHomeGatewayAskAnswerArtifact(json: string): HomeGatewayAskAnswerArtifact {
        return cast(JSON.parse(json), r("HomeGatewayAskAnswerArtifact"));
    }

    public static homeGatewayAskAnswerArtifactToJson(value: HomeGatewayAskAnswerArtifact): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskAnswerArtifact")), null, 2);
    }

    public static toHomeGatewayAskAnswerCommand(json: string): HomeGatewayAskAnswerCommand {
        return cast(JSON.parse(json), r("HomeGatewayAskAnswerCommand"));
    }

    public static homeGatewayAskAnswerCommandToJson(value: HomeGatewayAskAnswerCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskAnswerCommand")), null, 2);
    }

    public static toHomeGatewayAskAnswerResult(json: string): HomeGatewayAskAnswerResult {
        return cast(JSON.parse(json), r("HomeGatewayAskAnswerResult"));
    }

    public static homeGatewayAskAnswerResultToJson(value: HomeGatewayAskAnswerResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskAnswerResult")), null, 2);
    }

    public static toHomeGatewayAskChoice(json: string): HomeGatewayAskChoice {
        return cast(JSON.parse(json), r("HomeGatewayAskChoice"));
    }

    public static homeGatewayAskChoiceToJson(value: HomeGatewayAskChoice): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskChoice")), null, 2);
    }

    public static toHomeGatewayAskCommandBlock(json: string): HomeGatewayAskCommandBlock {
        return cast(JSON.parse(json), r("HomeGatewayAskCommandBlock"));
    }

    public static homeGatewayAskCommandBlockToJson(value: HomeGatewayAskCommandBlock): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskCommandBlock")), null, 2);
    }

    public static toHomeGatewayAskCommandOpen(json: string): HomeGatewayAskCommandOpen {
        return cast(JSON.parse(json), r("HomeGatewayAskCommandOpen"));
    }

    public static homeGatewayAskCommandOpenToJson(value: HomeGatewayAskCommandOpen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskCommandOpen")), null, 2);
    }

    public static toHomeGatewayAskCommandOpenResult(json: string): HomeGatewayAskCommandOpenResult {
        return cast(JSON.parse(json), r("HomeGatewayAskCommandOpenResult"));
    }

    public static homeGatewayAskCommandOpenResultToJson(value: HomeGatewayAskCommandOpenResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskCommandOpenResult")), null, 2);
    }

    public static toHomeGatewayAskCommandRun(json: string): HomeGatewayAskCommandRun {
        return cast(JSON.parse(json), r("HomeGatewayAskCommandRun"));
    }

    public static homeGatewayAskCommandRunToJson(value: HomeGatewayAskCommandRun): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskCommandRun")), null, 2);
    }

    public static toHomeGatewayAskCommandRunState(json: string): HomeGatewayAskCommandRunState {
        return cast(JSON.parse(json), r("HomeGatewayAskCommandRunState"));
    }

    public static homeGatewayAskCommandRunStateToJson(value: HomeGatewayAskCommandRunState): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskCommandRunState")), null, 2);
    }

    public static toHomeGatewayAskDefault(json: string): HomeGatewayAskDefault {
        return cast(JSON.parse(json), r("HomeGatewayAskDefault"));
    }

    public static homeGatewayAskDefaultToJson(value: HomeGatewayAskDefault): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskDefault")), null, 2);
    }

    public static toHomeGatewayAskDismissCommand(json: string): HomeGatewayAskDismissCommand {
        return cast(JSON.parse(json), r("HomeGatewayAskDismissCommand"));
    }

    public static homeGatewayAskDismissCommandToJson(value: HomeGatewayAskDismissCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskDismissCommand")), null, 2);
    }

    public static toHomeGatewayAskDismissResult(json: string): HomeGatewayAskDismissResult {
        return cast(JSON.parse(json), r("HomeGatewayAskDismissResult"));
    }

    public static homeGatewayAskDismissResultToJson(value: HomeGatewayAskDismissResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskDismissResult")), null, 2);
    }

    public static toHomeGatewayAskEvent(json: string): HomeGatewayAskEvent {
        return cast(JSON.parse(json), r("HomeGatewayAskEvent"));
    }

    public static homeGatewayAskEventToJson(value: HomeGatewayAskEvent): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskEvent")), null, 2);
    }

    public static toHomeGatewayAskFile(json: string): HomeGatewayAskFile {
        return cast(JSON.parse(json), r("HomeGatewayAskFile"));
    }

    public static homeGatewayAskFileToJson(value: HomeGatewayAskFile): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskFile")), null, 2);
    }

    public static toHomeGatewayAskImage(json: string): HomeGatewayAskImage {
        return cast(JSON.parse(json), r("HomeGatewayAskImage"));
    }

    public static homeGatewayAskImageToJson(value: HomeGatewayAskImage): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskImage")), null, 2);
    }

    public static toHomeGatewayAskImageChunk(json: string): HomeGatewayAskImageChunk {
        return cast(JSON.parse(json), r("HomeGatewayAskImageChunk"));
    }

    public static homeGatewayAskImageChunkToJson(value: HomeGatewayAskImageChunk): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskImageChunk")), null, 2);
    }

    public static toHomeGatewayAskImageError(json: string): HomeGatewayAskImageError {
        return cast(JSON.parse(json), r("HomeGatewayAskImageError"));
    }

    public static homeGatewayAskImageErrorToJson(value: HomeGatewayAskImageError): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskImageError")), null, 2);
    }

    public static toHomeGatewayAskNumberSpec(json: string): HomeGatewayAskNumberSpec {
        return cast(JSON.parse(json), r("HomeGatewayAskNumberSpec"));
    }

    public static homeGatewayAskNumberSpecToJson(value: HomeGatewayAskNumberSpec): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskNumberSpec")), null, 2);
    }

    public static toHomeGatewayAskPart(json: string): HomeGatewayAskPart {
        return cast(JSON.parse(json), r("HomeGatewayAskPart"));
    }

    public static homeGatewayAskPartToJson(value: HomeGatewayAskPart): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskPart")), null, 2);
    }

    public static toHomeGatewayAskPlace(json: string): HomeGatewayAskPlace {
        return cast(JSON.parse(json), r("HomeGatewayAskPlace"));
    }

    public static homeGatewayAskPlaceToJson(value: HomeGatewayAskPlace): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskPlace")), null, 2);
    }

    public static toHomeGatewayAskQuestion(json: string): HomeGatewayAskQuestion {
        return cast(JSON.parse(json), r("HomeGatewayAskQuestion"));
    }

    public static homeGatewayAskQuestionToJson(value: HomeGatewayAskQuestion): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskQuestion")), null, 2);
    }

    public static toHomeGatewayAskQuestionKind(json: string): HomeGatewayAskQuestionKind {
        return cast(JSON.parse(json), r("HomeGatewayAskQuestionKind"));
    }

    public static homeGatewayAskQuestionKindToJson(value: HomeGatewayAskQuestionKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskQuestionKind")), null, 2);
    }

    public static toHomeGatewayAskReply(json: string): HomeGatewayAskReply {
        return cast(JSON.parse(json), r("HomeGatewayAskReply"));
    }

    public static homeGatewayAskReplyToJson(value: HomeGatewayAskReply): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskReply")), null, 2);
    }

    public static toHomeGatewayAskSeedMentions(json: string): HomeGatewayAskSeedMentions {
        return cast(JSON.parse(json), r("HomeGatewayAskSeedMentions"));
    }

    public static homeGatewayAskSeedMentionsToJson(value: HomeGatewayAskSeedMentions): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskSeedMentions")), null, 2);
    }

    public static toHomeGatewayAskSeedMentionsResult(json: string): HomeGatewayAskSeedMentionsResult {
        return cast(JSON.parse(json), r("HomeGatewayAskSeedMentionsResult"));
    }

    public static homeGatewayAskSeedMentionsResultToJson(value: HomeGatewayAskSeedMentionsResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskSeedMentionsResult")), null, 2);
    }

    public static toHomeGatewayAskThread(json: string): HomeGatewayAskThread {
        return cast(JSON.parse(json), r("HomeGatewayAskThread"));
    }

    public static homeGatewayAskThreadToJson(value: HomeGatewayAskThread): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskThread")), null, 2);
    }

    public static toHomeGatewayAskWhen(json: string): HomeGatewayAskWhen {
        return cast(JSON.parse(json), r("HomeGatewayAskWhen"));
    }

    public static homeGatewayAskWhenToJson(value: HomeGatewayAskWhen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskWhen")), null, 2);
    }

    public static toHomeGatewayAskWhenOp(json: string): HomeGatewayAskWhenOp {
        return cast(JSON.parse(json), r("HomeGatewayAskWhenOp"));
    }

    public static homeGatewayAskWhenOpToJson(value: HomeGatewayAskWhenOp): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAskWhenOp")), null, 2);
    }

    public static toHomeGatewayAsks(json: string): HomeGatewayAsks {
        return cast(JSON.parse(json), r("HomeGatewayAsks"));
    }

    public static homeGatewayAsksToJson(value: HomeGatewayAsks): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAsks")), null, 2);
    }

    public static toHomeGatewayAttachmentDiscard(json: string): HomeGatewayAttachmentDiscard {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentDiscard"));
    }

    public static homeGatewayAttachmentDiscardToJson(value: HomeGatewayAttachmentDiscard): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentDiscard")), null, 2);
    }

    public static toHomeGatewayAttachmentDiscardResult(json: string): HomeGatewayAttachmentDiscardResult {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentDiscardResult"));
    }

    public static homeGatewayAttachmentDiscardResultToJson(value: HomeGatewayAttachmentDiscardResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentDiscardResult")), null, 2);
    }

    public static toHomeGatewayAttachmentOwner(json: string): HomeGatewayAttachmentOwner {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentOwner"));
    }

    public static homeGatewayAttachmentOwnerToJson(value: HomeGatewayAttachmentOwner): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentOwner")), null, 2);
    }

    public static toHomeGatewayAttachmentOwnerKind(json: string): HomeGatewayAttachmentOwnerKind {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentOwnerKind"));
    }

    public static homeGatewayAttachmentOwnerKindToJson(value: HomeGatewayAttachmentOwnerKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentOwnerKind")), null, 2);
    }

    public static toHomeGatewayAttachmentPut(json: string): HomeGatewayAttachmentPut {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentPut"));
    }

    public static homeGatewayAttachmentPutToJson(value: HomeGatewayAttachmentPut): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentPut")), null, 2);
    }

    public static toHomeGatewayAttachmentPutResult(json: string): HomeGatewayAttachmentPutResult {
        return cast(JSON.parse(json), r("HomeGatewayAttachmentPutResult"));
    }

    public static homeGatewayAttachmentPutResultToJson(value: HomeGatewayAttachmentPutResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttachmentPutResult")), null, 2);
    }

    public static toHomeGatewayAttnData(json: string): HomeGatewayAttnData {
        return cast(JSON.parse(json), r("HomeGatewayAttnData"));
    }

    public static homeGatewayAttnDataToJson(value: HomeGatewayAttnData): string {
        return JSON.stringify(uncast(value, r("HomeGatewayAttnData")), null, 2);
    }

    public static toHomeGatewayCardConfirm(json: string): HomeGatewayCardConfirm {
        return cast(JSON.parse(json), r("HomeGatewayCardConfirm"));
    }

    public static homeGatewayCardConfirmToJson(value: HomeGatewayCardConfirm): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardConfirm")), null, 2);
    }

    public static toHomeGatewayCardOpens(json: string): HomeGatewayCardOpens {
        return cast(JSON.parse(json), r("HomeGatewayCardOpens"));
    }

    public static homeGatewayCardOpensToJson(value: HomeGatewayCardOpens): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardOpens")), null, 2);
    }

    public static toHomeGatewayCardScreen(json: string): HomeGatewayCardScreen {
        return cast(JSON.parse(json), r("HomeGatewayCardScreen"));
    }

    public static homeGatewayCardScreenToJson(value: HomeGatewayCardScreen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardScreen")), null, 2);
    }

    public static toHomeGatewayCardSource(json: string): HomeGatewayCardSource {
        return cast(JSON.parse(json), r("HomeGatewayCardSource"));
    }

    public static homeGatewayCardSourceToJson(value: HomeGatewayCardSource): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardSource")), null, 2);
    }

    public static toHomeGatewayCardUnwatch(json: string): HomeGatewayCardUnwatch {
        return cast(JSON.parse(json), r("HomeGatewayCardUnwatch"));
    }

    public static homeGatewayCardUnwatchToJson(value: HomeGatewayCardUnwatch): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardUnwatch")), null, 2);
    }

    public static toHomeGatewayCardWatch(json: string): HomeGatewayCardWatch {
        return cast(JSON.parse(json), r("HomeGatewayCardWatch"));
    }

    public static homeGatewayCardWatchToJson(value: HomeGatewayCardWatch): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCardWatch")), null, 2);
    }

    public static toHomeGatewayChatAgent(json: string): HomeGatewayChatAgent {
        return cast(JSON.parse(json), r("HomeGatewayChatAgent"));
    }

    public static homeGatewayChatAgentToJson(value: HomeGatewayChatAgent): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatAgent")), null, 2);
    }

    public static toHomeGatewayChatAgentStatus(json: string): HomeGatewayChatAgentStatus {
        return cast(JSON.parse(json), r("HomeGatewayChatAgentStatus"));
    }

    public static homeGatewayChatAgentStatusToJson(value: HomeGatewayChatAgentStatus): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatAgentStatus")), null, 2);
    }

    public static toHomeGatewayChatApprovalChoice(json: string): HomeGatewayChatApprovalChoice {
        return cast(JSON.parse(json), r("HomeGatewayChatApprovalChoice"));
    }

    public static homeGatewayChatApprovalChoiceToJson(value: HomeGatewayChatApprovalChoice): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatApprovalChoice")), null, 2);
    }

    public static toHomeGatewayChatApprove(json: string): HomeGatewayChatApprove {
        return cast(JSON.parse(json), r("HomeGatewayChatApprove"));
    }

    public static homeGatewayChatApproveToJson(value: HomeGatewayChatApprove): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatApprove")), null, 2);
    }

    public static toHomeGatewayChatApproveResult(json: string): HomeGatewayChatApproveResult {
        return cast(JSON.parse(json), r("HomeGatewayChatApproveResult"));
    }

    public static homeGatewayChatApproveResultToJson(value: HomeGatewayChatApproveResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatApproveResult")), null, 2);
    }

    public static toHomeGatewayChatBackground(json: string): HomeGatewayChatBackground {
        return cast(JSON.parse(json), r("HomeGatewayChatBackground"));
    }

    public static homeGatewayChatBackgroundToJson(value: HomeGatewayChatBackground): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatBackground")), null, 2);
    }

    public static toHomeGatewayChatBringBack(json: string): HomeGatewayChatBringBack {
        return cast(JSON.parse(json), r("HomeGatewayChatBringBack"));
    }

    public static homeGatewayChatBringBackToJson(value: HomeGatewayChatBringBack): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatBringBack")), null, 2);
    }

    public static toHomeGatewayChatCallStop(json: string): HomeGatewayChatCallStop {
        return cast(JSON.parse(json), r("HomeGatewayChatCallStop"));
    }

    public static homeGatewayChatCallStopToJson(value: HomeGatewayChatCallStop): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatCallStop")), null, 2);
    }

    public static toHomeGatewayChatContinue(json: string): HomeGatewayChatContinue {
        return cast(JSON.parse(json), r("HomeGatewayChatContinue"));
    }

    public static homeGatewayChatContinueToJson(value: HomeGatewayChatContinue): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatContinue")), null, 2);
    }

    public static toHomeGatewayChatDismissFailure(json: string): HomeGatewayChatDismissFailure {
        return cast(JSON.parse(json), r("HomeGatewayChatDismissFailure"));
    }

    public static homeGatewayChatDismissFailureToJson(value: HomeGatewayChatDismissFailure): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDismissFailure")), null, 2);
    }

    public static toHomeGatewayChatDismissTarget(json: string): HomeGatewayChatDismissTarget {
        return cast(JSON.parse(json), r("HomeGatewayChatDismissTarget"));
    }

    public static homeGatewayChatDismissTargetToJson(value: HomeGatewayChatDismissTarget): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDismissTarget")), null, 2);
    }

    public static toHomeGatewayChatDraft(json: string): HomeGatewayChatDraft {
        return cast(JSON.parse(json), r("HomeGatewayChatDraft"));
    }

    public static homeGatewayChatDraftToJson(value: HomeGatewayChatDraft): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDraft")), null, 2);
    }

    public static toHomeGatewayChatDraftChanged(json: string): HomeGatewayChatDraftChanged {
        return cast(JSON.parse(json), r("HomeGatewayChatDraftChanged"));
    }

    public static homeGatewayChatDraftChangedToJson(value: HomeGatewayChatDraftChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDraftChanged")), null, 2);
    }

    public static toHomeGatewayChatDraftPicture(json: string): HomeGatewayChatDraftPicture {
        return cast(JSON.parse(json), r("HomeGatewayChatDraftPicture"));
    }

    public static homeGatewayChatDraftPictureToJson(value: HomeGatewayChatDraftPicture): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDraftPicture")), null, 2);
    }

    public static toHomeGatewayChatDraftSave(json: string): HomeGatewayChatDraftSave {
        return cast(JSON.parse(json), r("HomeGatewayChatDraftSave"));
    }

    public static homeGatewayChatDraftSaveToJson(value: HomeGatewayChatDraftSave): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDraftSave")), null, 2);
    }

    public static toHomeGatewayChatDraftSaveResult(json: string): HomeGatewayChatDraftSaveResult {
        return cast(JSON.parse(json), r("HomeGatewayChatDraftSaveResult"));
    }

    public static homeGatewayChatDraftSaveResultToJson(value: HomeGatewayChatDraftSaveResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDraftSaveResult")), null, 2);
    }

    public static toHomeGatewayChatDrafts(json: string): HomeGatewayChatDrafts {
        return cast(JSON.parse(json), r("HomeGatewayChatDrafts"));
    }

    public static homeGatewayChatDraftsToJson(value: HomeGatewayChatDrafts): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatDrafts")), null, 2);
    }

    public static toHomeGatewayChatFailure(json: string): HomeGatewayChatFailure {
        return cast(JSON.parse(json), r("HomeGatewayChatFailure"));
    }

    public static homeGatewayChatFailureToJson(value: HomeGatewayChatFailure): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFailure")), null, 2);
    }

    public static toHomeGatewayChatFailureKind(json: string): HomeGatewayChatFailureKind {
        return cast(JSON.parse(json), r("HomeGatewayChatFailureKind"));
    }

    public static homeGatewayChatFailureKindToJson(value: HomeGatewayChatFailureKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFailureKind")), null, 2);
    }

    public static toHomeGatewayChatFailureStep(json: string): HomeGatewayChatFailureStep {
        return cast(JSON.parse(json), r("HomeGatewayChatFailureStep"));
    }

    public static homeGatewayChatFailureStepToJson(value: HomeGatewayChatFailureStep): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFailureStep")), null, 2);
    }

    public static toHomeGatewayChatFileBring(json: string): HomeGatewayChatFileBring {
        return cast(JSON.parse(json), r("HomeGatewayChatFileBring"));
    }

    public static homeGatewayChatFileBringToJson(value: HomeGatewayChatFileBring): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFileBring")), null, 2);
    }

    public static toHomeGatewayChatFileBringResult(json: string): HomeGatewayChatFileBringResult {
        return cast(JSON.parse(json), r("HomeGatewayChatFileBringResult"));
    }

    public static homeGatewayChatFileBringResultToJson(value: HomeGatewayChatFileBringResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFileBringResult")), null, 2);
    }

    public static toHomeGatewayChatFileDiff(json: string): HomeGatewayChatFileDiff {
        return cast(JSON.parse(json), r("HomeGatewayChatFileDiff"));
    }

    public static homeGatewayChatFileDiffToJson(value: HomeGatewayChatFileDiff): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatFileDiff")), null, 2);
    }

    public static toHomeGatewayChatModel(json: string): HomeGatewayChatModel {
        return cast(JSON.parse(json), r("HomeGatewayChatModel"));
    }

    public static homeGatewayChatModelToJson(value: HomeGatewayChatModel): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatModel")), null, 2);
    }

    public static toHomeGatewayChatModels(json: string): HomeGatewayChatModels {
        return cast(JSON.parse(json), r("HomeGatewayChatModels"));
    }

    public static homeGatewayChatModelsToJson(value: HomeGatewayChatModels): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatModels")), null, 2);
    }

    public static toHomeGatewayChatModelsResult(json: string): HomeGatewayChatModelsResult {
        return cast(JSON.parse(json), r("HomeGatewayChatModelsResult"));
    }

    public static homeGatewayChatModelsResultToJson(value: HomeGatewayChatModelsResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatModelsResult")), null, 2);
    }

    public static toHomeGatewayChatNote(json: string): HomeGatewayChatNote {
        return cast(JSON.parse(json), r("HomeGatewayChatNote"));
    }

    public static homeGatewayChatNoteToJson(value: HomeGatewayChatNote): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatNote")), null, 2);
    }

    public static toHomeGatewayChatPicture(json: string): HomeGatewayChatPicture {
        return cast(JSON.parse(json), r("HomeGatewayChatPicture"));
    }

    public static homeGatewayChatPictureToJson(value: HomeGatewayChatPicture): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatPicture")), null, 2);
    }

    public static toHomeGatewayChatPictureChunk(json: string): HomeGatewayChatPictureChunk {
        return cast(JSON.parse(json), r("HomeGatewayChatPictureChunk"));
    }

    public static homeGatewayChatPictureChunkToJson(value: HomeGatewayChatPictureChunk): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatPictureChunk")), null, 2);
    }

    public static toHomeGatewayChatPictureError(json: string): HomeGatewayChatPictureError {
        return cast(JSON.parse(json), r("HomeGatewayChatPictureError"));
    }

    public static homeGatewayChatPictureErrorToJson(value: HomeGatewayChatPictureError): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatPictureError")), null, 2);
    }

    public static toHomeGatewayChatPointFiles(json: string): HomeGatewayChatPointFiles {
        return cast(JSON.parse(json), r("HomeGatewayChatPointFiles"));
    }

    public static homeGatewayChatPointFilesToJson(value: HomeGatewayChatPointFiles): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatPointFiles")), null, 2);
    }

    public static toHomeGatewayChatResult(json: string): HomeGatewayChatResult {
        return cast(JSON.parse(json), r("HomeGatewayChatResult"));
    }

    public static homeGatewayChatResultToJson(value: HomeGatewayChatResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatResult")), null, 2);
    }

    public static toHomeGatewayChatRows(json: string): HomeGatewayChatRows {
        return cast(JSON.parse(json), r("HomeGatewayChatRows"));
    }

    public static homeGatewayChatRowsToJson(value: HomeGatewayChatRows): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatRows")), null, 2);
    }

    public static toHomeGatewayChatRowsResult(json: string): HomeGatewayChatRowsResult {
        return cast(JSON.parse(json), r("HomeGatewayChatRowsResult"));
    }

    public static homeGatewayChatRowsResultToJson(value: HomeGatewayChatRowsResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatRowsResult")), null, 2);
    }

    public static toHomeGatewayChatStop(json: string): HomeGatewayChatStop {
        return cast(JSON.parse(json), r("HomeGatewayChatStop"));
    }

    public static homeGatewayChatStopToJson(value: HomeGatewayChatStop): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatStop")), null, 2);
    }

    public static toHomeGatewayChatStopTarget(json: string): HomeGatewayChatStopTarget {
        return cast(JSON.parse(json), r("HomeGatewayChatStopTarget"));
    }

    public static homeGatewayChatStopTargetToJson(value: HomeGatewayChatStopTarget): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatStopTarget")), null, 2);
    }

    public static toHomeGatewayChatTree(json: string): HomeGatewayChatTree {
        return cast(JSON.parse(json), r("HomeGatewayChatTree"));
    }

    public static homeGatewayChatTreeToJson(value: HomeGatewayChatTree): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatTree")), null, 2);
    }

    public static toHomeGatewayChatWatch(json: string): HomeGatewayChatWatch {
        return cast(JSON.parse(json), r("HomeGatewayChatWatch"));
    }

    public static homeGatewayChatWatchToJson(value: HomeGatewayChatWatch): string {
        return JSON.stringify(uncast(value, r("HomeGatewayChatWatch")), null, 2);
    }

    public static toHomeGatewayCheckState(json: string): HomeGatewayCheckState {
        return cast(JSON.parse(json), r("HomeGatewayCheckState"));
    }

    public static homeGatewayCheckStateToJson(value: HomeGatewayCheckState): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCheckState")), null, 2);
    }

    public static toHomeGatewayCheckTally(json: string): HomeGatewayCheckTally {
        return cast(JSON.parse(json), r("HomeGatewayCheckTally"));
    }

    public static homeGatewayCheckTallyToJson(value: HomeGatewayCheckTally): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCheckTally")), null, 2);
    }

    public static toHomeGatewayClosedDispatcher(json: string): HomeGatewayClosedDispatcher {
        return cast(JSON.parse(json), r("HomeGatewayClosedDispatcher"));
    }

    public static homeGatewayClosedDispatcherToJson(value: HomeGatewayClosedDispatcher): string {
        return JSON.stringify(uncast(value, r("HomeGatewayClosedDispatcher")), null, 2);
    }

    public static toHomeGatewayClosedLogo(json: string): HomeGatewayClosedLogo {
        return cast(JSON.parse(json), r("HomeGatewayClosedLogo"));
    }

    public static homeGatewayClosedLogoToJson(value: HomeGatewayClosedLogo): string {
        return JSON.stringify(uncast(value, r("HomeGatewayClosedLogo")), null, 2);
    }

    public static toHomeGatewayClosedWorker(json: string): HomeGatewayClosedWorker {
        return cast(JSON.parse(json), r("HomeGatewayClosedWorker"));
    }

    public static homeGatewayClosedWorkerToJson(value: HomeGatewayClosedWorker): string {
        return JSON.stringify(uncast(value, r("HomeGatewayClosedWorker")), null, 2);
    }

    public static toHomeGatewayCourierACK(json: string): HomeGatewayCourierACK {
        return cast(JSON.parse(json), r("HomeGatewayCourierACK"));
    }

    public static homeGatewayCourierACKToJson(value: HomeGatewayCourierACK): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCourierACK")), null, 2);
    }

    public static toHomeGatewayCourierClose(json: string): HomeGatewayCourierClose {
        return cast(JSON.parse(json), r("HomeGatewayCourierClose"));
    }

    public static homeGatewayCourierCloseToJson(value: HomeGatewayCourierClose): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCourierClose")), null, 2);
    }

    public static toHomeGatewayCourierEnded(json: string): HomeGatewayCourierEnded {
        return cast(JSON.parse(json), r("HomeGatewayCourierEnded"));
    }

    public static homeGatewayCourierEndedToJson(value: HomeGatewayCourierEnded): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCourierEnded")), null, 2);
    }

    public static toHomeGatewayCrewMemberBetweenSessions(json: string): HomeGatewayCrewMemberBetweenSessions {
        return cast(JSON.parse(json), r("HomeGatewayCrewMemberBetweenSessions"));
    }

    public static homeGatewayCrewMemberBetweenSessionsToJson(value: HomeGatewayCrewMemberBetweenSessions): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCrewMemberBetweenSessions")), null, 2);
    }

    public static toHomeGatewayCrewStart(json: string): HomeGatewayCrewStart {
        return cast(JSON.parse(json), r("HomeGatewayCrewStart"));
    }

    public static homeGatewayCrewStartToJson(value: HomeGatewayCrewStart): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCrewStart")), null, 2);
    }

    public static toHomeGatewayCrewStartResult(json: string): HomeGatewayCrewStartResult {
        return cast(JSON.parse(json), r("HomeGatewayCrewStartResult"));
    }

    public static homeGatewayCrewStartResultToJson(value: HomeGatewayCrewStartResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayCrewStartResult")), null, 2);
    }

    public static toHomeGatewayDataChange(json: string): HomeGatewayDataChange {
        return cast(JSON.parse(json), r("HomeGatewayDataChange"));
    }

    public static homeGatewayDataChangeToJson(value: HomeGatewayDataChange): string {
        return JSON.stringify(uncast(value, r("HomeGatewayDataChange")), null, 2);
    }

    public static toHomeGatewayDelegationRole(json: string): HomeGatewayDelegationRole {
        return cast(JSON.parse(json), r("HomeGatewayDelegationRole"));
    }

    public static homeGatewayDelegationRoleToJson(value: HomeGatewayDelegationRole): string {
        return JSON.stringify(uncast(value, r("HomeGatewayDelegationRole")), null, 2);
    }

    public static toHomeGatewayFileChunk(json: string): HomeGatewayFileChunk {
        return cast(JSON.parse(json), r("HomeGatewayFileChunk"));
    }

    public static homeGatewayFileChunkToJson(value: HomeGatewayFileChunk): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileChunk")), null, 2);
    }

    public static toHomeGatewayFileClose(json: string): HomeGatewayFileClose {
        return cast(JSON.parse(json), r("HomeGatewayFileClose"));
    }

    public static homeGatewayFileCloseToJson(value: HomeGatewayFileClose): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileClose")), null, 2);
    }

    public static toHomeGatewayFileCommentCommand(json: string): HomeGatewayFileCommentCommand {
        return cast(JSON.parse(json), r("HomeGatewayFileCommentCommand"));
    }

    public static homeGatewayFileCommentCommandToJson(value: HomeGatewayFileCommentCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileCommentCommand")), null, 2);
    }

    public static toHomeGatewayFileCommentMessage(json: string): HomeGatewayFileCommentMessage {
        return cast(JSON.parse(json), r("HomeGatewayFileCommentMessage"));
    }

    public static homeGatewayFileCommentMessageToJson(value: HomeGatewayFileCommentMessage): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileCommentMessage")), null, 2);
    }

    public static toHomeGatewayFileCommentResult(json: string): HomeGatewayFileCommentResult {
        return cast(JSON.parse(json), r("HomeGatewayFileCommentResult"));
    }

    public static homeGatewayFileCommentResultToJson(value: HomeGatewayFileCommentResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileCommentResult")), null, 2);
    }

    public static toHomeGatewayFileCommentThread(json: string): HomeGatewayFileCommentThread {
        return cast(JSON.parse(json), r("HomeGatewayFileCommentThread"));
    }

    public static homeGatewayFileCommentThreadToJson(value: HomeGatewayFileCommentThread): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileCommentThread")), null, 2);
    }

    public static toHomeGatewayFileComments(json: string): HomeGatewayFileComments {
        return cast(JSON.parse(json), r("HomeGatewayFileComments"));
    }

    public static homeGatewayFileCommentsToJson(value: HomeGatewayFileComments): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileComments")), null, 2);
    }

    public static toHomeGatewayFileCommentsResult(json: string): HomeGatewayFileCommentsResult {
        return cast(JSON.parse(json), r("HomeGatewayFileCommentsResult"));
    }

    public static homeGatewayFileCommentsResultToJson(value: HomeGatewayFileCommentsResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileCommentsResult")), null, 2);
    }

    public static toHomeGatewayFileError(json: string): HomeGatewayFileError {
        return cast(JSON.parse(json), r("HomeGatewayFileError"));
    }

    public static homeGatewayFileErrorToJson(value: HomeGatewayFileError): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileError")), null, 2);
    }

    public static toHomeGatewayFileKind(json: string): HomeGatewayFileKind {
        return cast(JSON.parse(json), r("HomeGatewayFileKind"));
    }

    public static homeGatewayFileKindToJson(value: HomeGatewayFileKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileKind")), null, 2);
    }

    public static toHomeGatewayFileOpen(json: string): HomeGatewayFileOpen {
        return cast(JSON.parse(json), r("HomeGatewayFileOpen"));
    }

    public static homeGatewayFileOpenToJson(value: HomeGatewayFileOpen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileOpen")), null, 2);
    }

    public static toHomeGatewayFileOpened(json: string): HomeGatewayFileOpened {
        return cast(JSON.parse(json), r("HomeGatewayFileOpened"));
    }

    public static homeGatewayFileOpenedToJson(value: HomeGatewayFileOpened): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileOpened")), null, 2);
    }

    public static toHomeGatewayFileShownBy(json: string): HomeGatewayFileShownBy {
        return cast(JSON.parse(json), r("HomeGatewayFileShownBy"));
    }

    public static homeGatewayFileShownByToJson(value: HomeGatewayFileShownBy): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFileShownBy")), null, 2);
    }

    public static toHomeGatewayFoundSeed(json: string): HomeGatewayFoundSeed {
        return cast(JSON.parse(json), r("HomeGatewayFoundSeed"));
    }

    public static homeGatewayFoundSeedToJson(value: HomeGatewayFoundSeed): string {
        return JSON.stringify(uncast(value, r("HomeGatewayFoundSeed")), null, 2);
    }

    public static toHomeGatewayGarden(json: string): HomeGatewayGarden {
        return cast(JSON.parse(json), r("HomeGatewayGarden"));
    }

    public static homeGatewayGardenToJson(value: HomeGatewayGarden): string {
        return JSON.stringify(uncast(value, r("HomeGatewayGarden")), null, 2);
    }

    public static toHomeGatewayGardenSearch(json: string): HomeGatewayGardenSearch {
        return cast(JSON.parse(json), r("HomeGatewayGardenSearch"));
    }

    public static homeGatewayGardenSearchToJson(value: HomeGatewayGardenSearch): string {
        return JSON.stringify(uncast(value, r("HomeGatewayGardenSearch")), null, 2);
    }

    public static toHomeGatewayGardenSearchResult(json: string): HomeGatewayGardenSearchResult {
        return cast(JSON.parse(json), r("HomeGatewayGardenSearchResult"));
    }

    public static homeGatewayGardenSearchResultToJson(value: HomeGatewayGardenSearchResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayGardenSearchResult")), null, 2);
    }

    public static toHomeGatewayGardenSeeds(json: string): HomeGatewayGardenSeeds {
        return cast(JSON.parse(json), r("HomeGatewayGardenSeeds"));
    }

    public static homeGatewayGardenSeedsToJson(value: HomeGatewayGardenSeeds): string {
        return JSON.stringify(uncast(value, r("HomeGatewayGardenSeeds")), null, 2);
    }

    public static toHomeGatewayHarnessLogo(json: string): HomeGatewayHarnessLogo {
        return cast(JSON.parse(json), r("HomeGatewayHarnessLogo"));
    }

    public static homeGatewayHarnessLogoToJson(value: HomeGatewayHarnessLogo): string {
        return JSON.stringify(uncast(value, r("HomeGatewayHarnessLogo")), null, 2);
    }

    public static toHomeGatewayHarnessLogoResult(json: string): HomeGatewayHarnessLogoResult {
        return cast(JSON.parse(json), r("HomeGatewayHarnessLogoResult"));
    }

    public static homeGatewayHarnessLogoResultToJson(value: HomeGatewayHarnessLogoResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayHarnessLogoResult")), null, 2);
    }

    public static toHomeGatewayHello(json: string): HomeGatewayHello {
        return cast(JSON.parse(json), r("HomeGatewayHello"));
    }

    public static homeGatewayHelloToJson(value: HomeGatewayHello): string {
        return JSON.stringify(uncast(value, r("HomeGatewayHello")), null, 2);
    }

    public static toHomeGatewayLaunch(json: string): HomeGatewayLaunch {
        return cast(JSON.parse(json), r("HomeGatewayLaunch"));
    }

    public static homeGatewayLaunchToJson(value: HomeGatewayLaunch): string {
        return JSON.stringify(uncast(value, r("HomeGatewayLaunch")), null, 2);
    }

    public static toHomeGatewayModel(json: string): HomeGatewayModel {
        return cast(JSON.parse(json), r("HomeGatewayModel"));
    }

    public static homeGatewayModelToJson(value: HomeGatewayModel): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModel")), null, 2);
    }

    public static toHomeGatewayModelGroup(json: string): HomeGatewayModelGroup {
        return cast(JSON.parse(json), r("HomeGatewayModelGroup"));
    }

    public static homeGatewayModelGroupToJson(value: HomeGatewayModelGroup): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModelGroup")), null, 2);
    }

    public static toHomeGatewayModule(json: string): HomeGatewayModule {
        return cast(JSON.parse(json), r("HomeGatewayModule"));
    }

    public static homeGatewayModuleToJson(value: HomeGatewayModule): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModule")), null, 2);
    }

    public static toHomeGatewayModuleChanged(json: string): HomeGatewayModuleChanged {
        return cast(JSON.parse(json), r("HomeGatewayModuleChanged"));
    }

    public static homeGatewayModuleChangedToJson(value: HomeGatewayModuleChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleChanged")), null, 2);
    }

    public static toHomeGatewayModuleDataIn(json: string): HomeGatewayModuleDataIn {
        return cast(JSON.parse(json), r("HomeGatewayModuleDataIn"));
    }

    public static homeGatewayModuleDataInToJson(value: HomeGatewayModuleDataIn): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleDataIn")), null, 2);
    }

    public static toHomeGatewayModuleLocalData(json: string): HomeGatewayModuleLocalData {
        return cast(JSON.parse(json), r("HomeGatewayModuleLocalData"));
    }

    public static homeGatewayModuleLocalDataToJson(value: HomeGatewayModuleLocalData): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleLocalData")), null, 2);
    }

    public static toHomeGatewayModuleResult(json: string): HomeGatewayModuleResult {
        return cast(JSON.parse(json), r("HomeGatewayModuleResult"));
    }

    public static homeGatewayModuleResultToJson(value: HomeGatewayModuleResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleResult")), null, 2);
    }

    public static toHomeGatewayModuleRun(json: string): HomeGatewayModuleRun {
        return cast(JSON.parse(json), r("HomeGatewayModuleRun"));
    }

    public static homeGatewayModuleRunToJson(value: HomeGatewayModuleRun): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleRun")), null, 2);
    }

    public static toHomeGatewayModuleScreen(json: string): HomeGatewayModuleScreen {
        return cast(JSON.parse(json), r("HomeGatewayModuleScreen"));
    }

    public static homeGatewayModuleScreenToJson(value: HomeGatewayModuleScreen): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleScreen")), null, 2);
    }

    public static toHomeGatewayModuleSources(json: string): HomeGatewayModuleSources {
        return cast(JSON.parse(json), r("HomeGatewayModuleSources"));
    }

    public static homeGatewayModuleSourcesToJson(value: HomeGatewayModuleSources): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleSources")), null, 2);
    }

    public static toHomeGatewayModuleWrite(json: string): HomeGatewayModuleWrite {
        return cast(JSON.parse(json), r("HomeGatewayModuleWrite"));
    }

    public static homeGatewayModuleWriteToJson(value: HomeGatewayModuleWrite): string {
        return JSON.stringify(uncast(value, r("HomeGatewayModuleWrite")), null, 2);
    }

    public static toHomeGatewayNeedsYou(json: string): HomeGatewayNeedsYou {
        return cast(JSON.parse(json), r("HomeGatewayNeedsYou"));
    }

    public static homeGatewayNeedsYouToJson(value: HomeGatewayNeedsYou): string {
        return JSON.stringify(uncast(value, r("HomeGatewayNeedsYou")), null, 2);
    }

    public static toHomeGatewayNotebookEntry(json: string): HomeGatewayNotebookEntry {
        return cast(JSON.parse(json), r("HomeGatewayNotebookEntry"));
    }

    public static homeGatewayNotebookEntryToJson(value: HomeGatewayNotebookEntry): string {
        return JSON.stringify(uncast(value, r("HomeGatewayNotebookEntry")), null, 2);
    }

    public static toHomeGatewayNotebookFolder(json: string): HomeGatewayNotebookFolder {
        return cast(JSON.parse(json), r("HomeGatewayNotebookFolder"));
    }

    public static homeGatewayNotebookFolderToJson(value: HomeGatewayNotebookFolder): string {
        return JSON.stringify(uncast(value, r("HomeGatewayNotebookFolder")), null, 2);
    }

    public static toHomeGatewayNotebookNotes(json: string): HomeGatewayNotebookNotes {
        return cast(JSON.parse(json), r("HomeGatewayNotebookNotes"));
    }

    public static homeGatewayNotebookNotesToJson(value: HomeGatewayNotebookNotes): string {
        return JSON.stringify(uncast(value, r("HomeGatewayNotebookNotes")), null, 2);
    }

    public static toHomeGatewayNotebookResult(json: string): HomeGatewayNotebookResult {
        return cast(JSON.parse(json), r("HomeGatewayNotebookResult"));
    }

    public static homeGatewayNotebookResultToJson(value: HomeGatewayNotebookResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayNotebookResult")), null, 2);
    }

    public static toHomeGatewayPairingRevoke(json: string): HomeGatewayPairingRevoke {
        return cast(JSON.parse(json), r("HomeGatewayPairingRevoke"));
    }

    public static homeGatewayPairingRevokeToJson(value: HomeGatewayPairingRevoke): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPairingRevoke")), null, 2);
    }

    public static toHomeGatewayPairingRevokeResult(json: string): HomeGatewayPairingRevokeResult {
        return cast(JSON.parse(json), r("HomeGatewayPairingRevokeResult"));
    }

    public static homeGatewayPairingRevokeResultToJson(value: HomeGatewayPairingRevokeResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPairingRevokeResult")), null, 2);
    }

    public static toHomeGatewayPing(json: string): HomeGatewayPing {
        return cast(JSON.parse(json), r("HomeGatewayPing"));
    }

    public static homeGatewayPingToJson(value: HomeGatewayPing): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPing")), null, 2);
    }

    public static toHomeGatewayPlan(json: string): HomeGatewayPlan {
        return cast(JSON.parse(json), r("HomeGatewayPlan"));
    }

    public static homeGatewayPlanToJson(value: HomeGatewayPlan): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlan")), null, 2);
    }

    public static toHomeGatewayPlanGet(json: string): HomeGatewayPlanGet {
        return cast(JSON.parse(json), r("HomeGatewayPlanGet"));
    }

    public static homeGatewayPlanGetToJson(value: HomeGatewayPlanGet): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanGet")), null, 2);
    }

    public static toHomeGatewayPlanMark(json: string): HomeGatewayPlanMark {
        return cast(JSON.parse(json), r("HomeGatewayPlanMark"));
    }

    public static homeGatewayPlanMarkToJson(value: HomeGatewayPlanMark): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanMark")), null, 2);
    }

    public static toHomeGatewayPlanMarkKind(json: string): HomeGatewayPlanMarkKind {
        return cast(JSON.parse(json), r("HomeGatewayPlanMarkKind"));
    }

    public static homeGatewayPlanMarkKindToJson(value: HomeGatewayPlanMarkKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanMarkKind")), null, 2);
    }

    public static toHomeGatewayPlanRead(json: string): HomeGatewayPlanRead {
        return cast(JSON.parse(json), r("HomeGatewayPlanRead"));
    }

    public static homeGatewayPlanReadToJson(value: HomeGatewayPlanRead): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanRead")), null, 2);
    }

    public static toHomeGatewayPlanReview(json: string): HomeGatewayPlanReview {
        return cast(JSON.parse(json), r("HomeGatewayPlanReview"));
    }

    public static homeGatewayPlanReviewToJson(value: HomeGatewayPlanReview): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanReview")), null, 2);
    }

    public static toHomeGatewayPlanReviewChanged(json: string): HomeGatewayPlanReviewChanged {
        return cast(JSON.parse(json), r("HomeGatewayPlanReviewChanged"));
    }

    public static homeGatewayPlanReviewChangedToJson(value: HomeGatewayPlanReviewChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanReviewChanged")), null, 2);
    }

    public static toHomeGatewayPlanReviewSend(json: string): HomeGatewayPlanReviewSend {
        return cast(JSON.parse(json), r("HomeGatewayPlanReviewSend"));
    }

    public static homeGatewayPlanReviewSendToJson(value: HomeGatewayPlanReviewSend): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanReviewSend")), null, 2);
    }

    public static toHomeGatewayPlanReviewSendResult(json: string): HomeGatewayPlanReviewSendResult {
        return cast(JSON.parse(json), r("HomeGatewayPlanReviewSendResult"));
    }

    public static homeGatewayPlanReviewSendResultToJson(value: HomeGatewayPlanReviewSendResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlanReviewSendResult")), null, 2);
    }

    public static toHomeGatewayPlotProgress(json: string): HomeGatewayPlotProgress {
        return cast(JSON.parse(json), r("HomeGatewayPlotProgress"));
    }

    public static homeGatewayPlotProgressToJson(value: HomeGatewayPlotProgress): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPlotProgress")), null, 2);
    }

    public static toHomeGatewayPointFiles(json: string): HomeGatewayPointFiles {
        return cast(JSON.parse(json), r("HomeGatewayPointFiles"));
    }

    public static homeGatewayPointFilesToJson(value: HomeGatewayPointFiles): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPointFiles")), null, 2);
    }

    public static toHomeGatewayPong(json: string): HomeGatewayPong {
        return cast(JSON.parse(json), r("HomeGatewayPong"));
    }

    public static homeGatewayPongToJson(value: HomeGatewayPong): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPong")), null, 2);
    }

    public static toHomeGatewayProfile(json: string): HomeGatewayProfile {
        return cast(JSON.parse(json), r("HomeGatewayProfile"));
    }

    public static homeGatewayProfileToJson(value: HomeGatewayProfile): string {
        return JSON.stringify(uncast(value, r("HomeGatewayProfile")), null, 2);
    }

    public static toHomeGatewayPushBell(json: string): HomeGatewayPushBell {
        return cast(JSON.parse(json), r("HomeGatewayPushBell"));
    }

    public static homeGatewayPushBellToJson(value: HomeGatewayPushBell): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBell")), null, 2);
    }

    public static toHomeGatewayPushBellClear(json: string): HomeGatewayPushBellClear {
        return cast(JSON.parse(json), r("HomeGatewayPushBellClear"));
    }

    public static homeGatewayPushBellClearToJson(value: HomeGatewayPushBellClear): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBellClear")), null, 2);
    }

    public static toHomeGatewayPushBellClearResult(json: string): HomeGatewayPushBellClearResult {
        return cast(JSON.parse(json), r("HomeGatewayPushBellClearResult"));
    }

    public static homeGatewayPushBellClearResultToJson(value: HomeGatewayPushBellClearResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBellClearResult")), null, 2);
    }

    public static toHomeGatewayPushBellScope(json: string): HomeGatewayPushBellScope {
        return cast(JSON.parse(json), r("HomeGatewayPushBellScope"));
    }

    public static homeGatewayPushBellScopeToJson(value: HomeGatewayPushBellScope): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBellScope")), null, 2);
    }

    public static toHomeGatewayPushBellSet(json: string): HomeGatewayPushBellSet {
        return cast(JSON.parse(json), r("HomeGatewayPushBellSet"));
    }

    public static homeGatewayPushBellSetToJson(value: HomeGatewayPushBellSet): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBellSet")), null, 2);
    }

    public static toHomeGatewayPushBellSetResult(json: string): HomeGatewayPushBellSetResult {
        return cast(JSON.parse(json), r("HomeGatewayPushBellSetResult"));
    }

    public static homeGatewayPushBellSetResultToJson(value: HomeGatewayPushBellSetResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushBellSetResult")), null, 2);
    }

    public static toHomeGatewayPushKey(json: string): HomeGatewayPushKey {
        return cast(JSON.parse(json), r("HomeGatewayPushKey"));
    }

    public static homeGatewayPushKeyToJson(value: HomeGatewayPushKey): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushKey")), null, 2);
    }

    public static toHomeGatewayPushLevel(json: string): HomeGatewayPushLevel {
        return cast(JSON.parse(json), r("HomeGatewayPushLevel"));
    }

    public static homeGatewayPushLevelToJson(value: HomeGatewayPushLevel): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushLevel")), null, 2);
    }

    public static toHomeGatewayPushNotify(json: string): HomeGatewayPushNotify {
        return cast(JSON.parse(json), r("HomeGatewayPushNotify"));
    }

    public static homeGatewayPushNotifyToJson(value: HomeGatewayPushNotify): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushNotify")), null, 2);
    }

    public static toHomeGatewayPushPrefs(json: string): HomeGatewayPushPrefs {
        return cast(JSON.parse(json), r("HomeGatewayPushPrefs"));
    }

    public static homeGatewayPushPrefsToJson(value: HomeGatewayPushPrefs): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushPrefs")), null, 2);
    }

    public static toHomeGatewayPushPrefsEvent(json: string): HomeGatewayPushPrefsEvent {
        return cast(JSON.parse(json), r("HomeGatewayPushPrefsEvent"));
    }

    public static homeGatewayPushPrefsEventToJson(value: HomeGatewayPushPrefsEvent): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushPrefsEvent")), null, 2);
    }

    public static toHomeGatewayPushPrefsSet(json: string): HomeGatewayPushPrefsSet {
        return cast(JSON.parse(json), r("HomeGatewayPushPrefsSet"));
    }

    public static homeGatewayPushPrefsSetToJson(value: HomeGatewayPushPrefsSet): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushPrefsSet")), null, 2);
    }

    public static toHomeGatewayPushPrefsSetResult(json: string): HomeGatewayPushPrefsSetResult {
        return cast(JSON.parse(json), r("HomeGatewayPushPrefsSetResult"));
    }

    public static homeGatewayPushPrefsSetResultToJson(value: HomeGatewayPushPrefsSetResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushPrefsSetResult")), null, 2);
    }

    public static toHomeGatewayPushRules(json: string): HomeGatewayPushRules {
        return cast(JSON.parse(json), r("HomeGatewayPushRules"));
    }

    public static homeGatewayPushRulesToJson(value: HomeGatewayPushRules): string {
        return JSON.stringify(uncast(value, r("HomeGatewayPushRules")), null, 2);
    }

    public static toHomeGatewayQueueFoldSet(json: string): HomeGatewayQueueFoldSet {
        return cast(JSON.parse(json), r("HomeGatewayQueueFoldSet"));
    }

    public static homeGatewayQueueFoldSetToJson(value: HomeGatewayQueueFoldSet): string {
        return JSON.stringify(uncast(value, r("HomeGatewayQueueFoldSet")), null, 2);
    }

    public static toHomeGatewayQueueFoldSetResult(json: string): HomeGatewayQueueFoldSetResult {
        return cast(JSON.parse(json), r("HomeGatewayQueueFoldSetResult"));
    }

    public static homeGatewayQueueFoldSetResultToJson(value: HomeGatewayQueueFoldSetResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayQueueFoldSetResult")), null, 2);
    }

    public static toHomeGatewayQueueOrder(json: string): HomeGatewayQueueOrder {
        return cast(JSON.parse(json), r("HomeGatewayQueueOrder"));
    }

    public static homeGatewayQueueOrderToJson(value: HomeGatewayQueueOrder): string {
        return JSON.stringify(uncast(value, r("HomeGatewayQueueOrder")), null, 2);
    }

    public static toHomeGatewayQueuePlace(json: string): HomeGatewayQueuePlace {
        return cast(JSON.parse(json), r("HomeGatewayQueuePlace"));
    }

    public static homeGatewayQueuePlaceToJson(value: HomeGatewayQueuePlace): string {
        return JSON.stringify(uncast(value, r("HomeGatewayQueuePlace")), null, 2);
    }

    public static toHomeGatewayRefused(json: string): HomeGatewayRefused {
        return cast(JSON.parse(json), r("HomeGatewayRefused"));
    }

    public static homeGatewayRefusedToJson(value: HomeGatewayRefused): string {
        return JSON.stringify(uncast(value, r("HomeGatewayRefused")), null, 2);
    }

    public static toHomeGatewayResolvedRef(json: string): HomeGatewayResolvedRef {
        return cast(JSON.parse(json), r("HomeGatewayResolvedRef"));
    }

    public static homeGatewayResolvedRefToJson(value: HomeGatewayResolvedRef): string {
        return JSON.stringify(uncast(value, r("HomeGatewayResolvedRef")), null, 2);
    }

    public static toHomeGatewayResolvedSlug(json: string): HomeGatewayResolvedSlug {
        return cast(JSON.parse(json), r("HomeGatewayResolvedSlug"));
    }

    public static homeGatewayResolvedSlugToJson(value: HomeGatewayResolvedSlug): string {
        return JSON.stringify(uncast(value, r("HomeGatewayResolvedSlug")), null, 2);
    }

    public static toHomeGatewaySeed(json: string): HomeGatewaySeed {
        return cast(JSON.parse(json), r("HomeGatewaySeed"));
    }

    public static homeGatewaySeedToJson(value: HomeGatewaySeed): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeed")), null, 2);
    }

    public static toHomeGatewaySeedBlockToggle(json: string): HomeGatewaySeedBlockToggle {
        return cast(JSON.parse(json), r("HomeGatewaySeedBlockToggle"));
    }

    public static homeGatewaySeedBlockToggleToJson(value: HomeGatewaySeedBlockToggle): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedBlockToggle")), null, 2);
    }

    public static toHomeGatewaySeedBodyChunk(json: string): HomeGatewaySeedBodyChunk {
        return cast(JSON.parse(json), r("HomeGatewaySeedBodyChunk"));
    }

    public static homeGatewaySeedBodyChunkToJson(value: HomeGatewaySeedBodyChunk): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedBodyChunk")), null, 2);
    }

    public static toHomeGatewaySeedBodyFormat(json: string): HomeGatewaySeedBodyFormat {
        return cast(JSON.parse(json), r("HomeGatewaySeedBodyFormat"));
    }

    public static homeGatewaySeedBodyFormatToJson(value: HomeGatewaySeedBodyFormat): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedBodyFormat")), null, 2);
    }

    public static toHomeGatewaySeedBodyGet(json: string): HomeGatewaySeedBodyGet {
        return cast(JSON.parse(json), r("HomeGatewaySeedBodyGet"));
    }

    public static homeGatewaySeedBodyGetToJson(value: HomeGatewaySeedBodyGet): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedBodyGet")), null, 2);
    }

    public static toHomeGatewaySeedBodyMismatch(json: string): HomeGatewaySeedBodyMismatch {
        return cast(JSON.parse(json), r("HomeGatewaySeedBodyMismatch"));
    }

    public static homeGatewaySeedBodyMismatchToJson(value: HomeGatewaySeedBodyMismatch): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedBodyMismatch")), null, 2);
    }

    public static toHomeGatewaySeedChanged(json: string): HomeGatewaySeedChanged {
        return cast(JSON.parse(json), r("HomeGatewaySeedChanged"));
    }

    public static homeGatewaySeedChangedToJson(value: HomeGatewaySeedChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedChanged")), null, 2);
    }

    public static toHomeGatewaySeedCheck(json: string): HomeGatewaySeedCheck {
        return cast(JSON.parse(json), r("HomeGatewaySeedCheck"));
    }

    public static homeGatewaySeedCheckToJson(value: HomeGatewaySeedCheck): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedCheck")), null, 2);
    }

    public static toHomeGatewaySeedDetail(json: string): HomeGatewaySeedDetail {
        return cast(JSON.parse(json), r("HomeGatewaySeedDetail"));
    }

    public static homeGatewaySeedDetailToJson(value: HomeGatewaySeedDetail): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedDetail")), null, 2);
    }

    public static toHomeGatewaySeedError(json: string): HomeGatewaySeedError {
        return cast(JSON.parse(json), r("HomeGatewaySeedError"));
    }

    public static homeGatewaySeedErrorToJson(value: HomeGatewaySeedError): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedError")), null, 2);
    }

    public static toHomeGatewaySeedGet(json: string): HomeGatewaySeedGet {
        return cast(JSON.parse(json), r("HomeGatewaySeedGet"));
    }

    public static homeGatewaySeedGetToJson(value: HomeGatewaySeedGet): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedGet")), null, 2);
    }

    public static toHomeGatewaySeedLogEntry(json: string): HomeGatewaySeedLogEntry {
        return cast(JSON.parse(json), r("HomeGatewaySeedLogEntry"));
    }

    public static homeGatewaySeedLogEntryToJson(value: HomeGatewaySeedLogEntry): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedLogEntry")), null, 2);
    }

    public static toHomeGatewaySeedLookup(json: string): HomeGatewaySeedLookup {
        return cast(JSON.parse(json), r("HomeGatewaySeedLookup"));
    }

    public static homeGatewaySeedLookupToJson(value: HomeGatewaySeedLookup): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedLookup")), null, 2);
    }

    public static toHomeGatewaySeedLookupResult(json: string): HomeGatewaySeedLookupResult {
        return cast(JSON.parse(json), r("HomeGatewaySeedLookupResult"));
    }

    public static homeGatewaySeedLookupResultToJson(value: HomeGatewaySeedLookupResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedLookupResult")), null, 2);
    }

    public static toHomeGatewaySeedMention(json: string): HomeGatewaySeedMention {
        return cast(JSON.parse(json), r("HomeGatewaySeedMention"));
    }

    public static homeGatewaySeedMentionToJson(value: HomeGatewaySeedMention): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedMention")), null, 2);
    }

    public static toHomeGatewaySeedMove(json: string): HomeGatewaySeedMove {
        return cast(JSON.parse(json), r("HomeGatewaySeedMove"));
    }

    public static homeGatewaySeedMoveToJson(value: HomeGatewaySeedMove): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedMove")), null, 2);
    }

    public static toHomeGatewaySeedNoteCommand(json: string): HomeGatewaySeedNoteCommand {
        return cast(JSON.parse(json), r("HomeGatewaySeedNoteCommand"));
    }

    public static homeGatewaySeedNoteCommandToJson(value: HomeGatewaySeedNoteCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedNoteCommand")), null, 2);
    }

    public static toHomeGatewaySeedResult(json: string): HomeGatewaySeedResult {
        return cast(JSON.parse(json), r("HomeGatewaySeedResult"));
    }

    public static homeGatewaySeedResultToJson(value: HomeGatewaySeedResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedResult")), null, 2);
    }

    public static toHomeGatewaySeedStatus(json: string): HomeGatewaySeedStatus {
        return cast(JSON.parse(json), r("HomeGatewaySeedStatus"));
    }

    public static homeGatewaySeedStatusToJson(value: HomeGatewaySeedStatus): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedStatus")), null, 2);
    }

    public static toHomeGatewaySeedVerb(json: string): HomeGatewaySeedVerb {
        return cast(JSON.parse(json), r("HomeGatewaySeedVerb"));
    }

    public static homeGatewaySeedVerbToJson(value: HomeGatewaySeedVerb): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedVerb")), null, 2);
    }

    public static toHomeGatewaySeedWait(json: string): HomeGatewaySeedWait {
        return cast(JSON.parse(json), r("HomeGatewaySeedWait"));
    }

    public static homeGatewaySeedWaitToJson(value: HomeGatewaySeedWait): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedWait")), null, 2);
    }

    public static toHomeGatewaySeedWaitAction(json: string): HomeGatewaySeedWaitAction {
        return cast(JSON.parse(json), r("HomeGatewaySeedWaitAction"));
    }

    public static homeGatewaySeedWaitActionToJson(value: HomeGatewaySeedWaitAction): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedWaitAction")), null, 2);
    }

    public static toHomeGatewaySeedWaitEndCommand(json: string): HomeGatewaySeedWaitEndCommand {
        return cast(JSON.parse(json), r("HomeGatewaySeedWaitEndCommand"));
    }

    public static homeGatewaySeedWaitEndCommandToJson(value: HomeGatewaySeedWaitEndCommand): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySeedWaitEndCommand")), null, 2);
    }

    public static toHomeGatewaySentPlanMark(json: string): HomeGatewaySentPlanMark {
        return cast(JSON.parse(json), r("HomeGatewaySentPlanMark"));
    }

    public static homeGatewaySentPlanMarkToJson(value: HomeGatewaySentPlanMark): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySentPlanMark")), null, 2);
    }

    public static toHomeGatewaySession(json: string): HomeGatewaySession {
        return cast(JSON.parse(json), r("HomeGatewaySession"));
    }

    public static homeGatewaySessionToJson(value: HomeGatewaySession): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySession")), null, 2);
    }

    public static toHomeGatewaySessionClose(json: string): HomeGatewaySessionClose {
        return cast(JSON.parse(json), r("HomeGatewaySessionClose"));
    }

    public static homeGatewaySessionCloseToJson(value: HomeGatewaySessionClose): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionClose")), null, 2);
    }

    public static toHomeGatewaySessionCloseResult(json: string): HomeGatewaySessionCloseResult {
        return cast(JSON.parse(json), r("HomeGatewaySessionCloseResult"));
    }

    public static homeGatewaySessionCloseResultToJson(value: HomeGatewaySessionCloseResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionCloseResult")), null, 2);
    }

    public static toHomeGatewaySessionFile(json: string): HomeGatewaySessionFile {
        return cast(JSON.parse(json), r("HomeGatewaySessionFile"));
    }

    public static homeGatewaySessionFileToJson(value: HomeGatewaySessionFile): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionFile")), null, 2);
    }

    public static toHomeGatewaySessionFileUse(json: string): HomeGatewaySessionFileUse {
        return cast(JSON.parse(json), r("HomeGatewaySessionFileUse"));
    }

    public static homeGatewaySessionFileUseToJson(value: HomeGatewaySessionFileUse): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionFileUse")), null, 2);
    }

    public static toHomeGatewaySessionFiles(json: string): HomeGatewaySessionFiles {
        return cast(JSON.parse(json), r("HomeGatewaySessionFiles"));
    }

    public static homeGatewaySessionFilesToJson(value: HomeGatewaySessionFiles): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionFiles")), null, 2);
    }

    public static toHomeGatewaySessionFilesResult(json: string): HomeGatewaySessionFilesResult {
        return cast(JSON.parse(json), r("HomeGatewaySessionFilesResult"));
    }

    public static homeGatewaySessionFilesResultToJson(value: HomeGatewaySessionFilesResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionFilesResult")), null, 2);
    }

    public static toHomeGatewaySessionKind(json: string): HomeGatewaySessionKind {
        return cast(JSON.parse(json), r("HomeGatewaySessionKind"));
    }

    public static homeGatewaySessionKindToJson(value: HomeGatewaySessionKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionKind")), null, 2);
    }

    public static toHomeGatewaySessionReopen(json: string): HomeGatewaySessionReopen {
        return cast(JSON.parse(json), r("HomeGatewaySessionReopen"));
    }

    public static homeGatewaySessionReopenToJson(value: HomeGatewaySessionReopen): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionReopen")), null, 2);
    }

    public static toHomeGatewaySessionReopenResult(json: string): HomeGatewaySessionReopenResult {
        return cast(JSON.parse(json), r("HomeGatewaySessionReopenResult"));
    }

    public static homeGatewaySessionReopenResultToJson(value: HomeGatewaySessionReopenResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionReopenResult")), null, 2);
    }

    public static toHomeGatewaySessionSettle(json: string): HomeGatewaySessionSettle {
        return cast(JSON.parse(json), r("HomeGatewaySessionSettle"));
    }

    public static homeGatewaySessionSettleToJson(value: HomeGatewaySessionSettle): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionSettle")), null, 2);
    }

    public static toHomeGatewaySessionSettleResult(json: string): HomeGatewaySessionSettleResult {
        return cast(JSON.parse(json), r("HomeGatewaySessionSettleResult"));
    }

    public static homeGatewaySessionSettleResultToJson(value: HomeGatewaySessionSettleResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionSettleResult")), null, 2);
    }

    public static toHomeGatewaySessionState(json: string): HomeGatewaySessionState {
        return cast(JSON.parse(json), r("HomeGatewaySessionState"));
    }

    public static homeGatewaySessionStateToJson(value: HomeGatewaySessionState): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionState")), null, 2);
    }

    public static toHomeGatewaySessions(json: string): HomeGatewaySessions {
        return cast(JSON.parse(json), r("HomeGatewaySessions"));
    }

    public static homeGatewaySessionsToJson(value: HomeGatewaySessions): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessions")), null, 2);
    }

    public static toHomeGatewaySessionsClosed(json: string): HomeGatewaySessionsClosed {
        return cast(JSON.parse(json), r("HomeGatewaySessionsClosed"));
    }

    public static homeGatewaySessionsClosedToJson(value: HomeGatewaySessionsClosed): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionsClosed")), null, 2);
    }

    public static toHomeGatewaySessionsClosedResult(json: string): HomeGatewaySessionsClosedResult {
        return cast(JSON.parse(json), r("HomeGatewaySessionsClosedResult"));
    }

    public static homeGatewaySessionsClosedResultToJson(value: HomeGatewaySessionsClosedResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySessionsClosedResult")), null, 2);
    }

    public static toHomeGatewayShareDiscard(json: string): HomeGatewayShareDiscard {
        return cast(JSON.parse(json), r("HomeGatewayShareDiscard"));
    }

    public static homeGatewayShareDiscardToJson(value: HomeGatewayShareDiscard): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareDiscard")), null, 2);
    }

    public static toHomeGatewayShareDiscardResult(json: string): HomeGatewayShareDiscardResult {
        return cast(JSON.parse(json), r("HomeGatewayShareDiscardResult"));
    }

    public static homeGatewayShareDiscardResultToJson(value: HomeGatewayShareDiscardResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareDiscardResult")), null, 2);
    }

    public static toHomeGatewayShareFile(json: string): HomeGatewayShareFile {
        return cast(JSON.parse(json), r("HomeGatewayShareFile"));
    }

    public static homeGatewayShareFileToJson(value: HomeGatewayShareFile): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareFile")), null, 2);
    }

    public static toHomeGatewayShareFileResult(json: string): HomeGatewayShareFileResult {
        return cast(JSON.parse(json), r("HomeGatewayShareFileResult"));
    }

    public static homeGatewayShareFileResultToJson(value: HomeGatewayShareFileResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareFileResult")), null, 2);
    }

    public static toHomeGatewayShareSend(json: string): HomeGatewayShareSend {
        return cast(JSON.parse(json), r("HomeGatewayShareSend"));
    }

    public static homeGatewayShareSendToJson(value: HomeGatewayShareSend): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareSend")), null, 2);
    }

    public static toHomeGatewayShareSendResult(json: string): HomeGatewayShareSendResult {
        return cast(JSON.parse(json), r("HomeGatewayShareSendResult"));
    }

    public static homeGatewayShareSendResultToJson(value: HomeGatewayShareSendResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewayShareSendResult")), null, 2);
    }

    public static toHomeGatewaySurfaceAction(json: string): HomeGatewaySurfaceAction {
        return cast(JSON.parse(json), r("HomeGatewaySurfaceAction"));
    }

    public static homeGatewaySurfaceActionToJson(value: HomeGatewaySurfaceAction): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySurfaceAction")), null, 2);
    }

    public static toHomeGatewaySurfaceActionResult(json: string): HomeGatewaySurfaceActionResult {
        return cast(JSON.parse(json), r("HomeGatewaySurfaceActionResult"));
    }

    public static homeGatewaySurfaceActionResultToJson(value: HomeGatewaySurfaceActionResult): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySurfaceActionResult")), null, 2);
    }

    public static toHomeGatewaySurfaceChanged(json: string): HomeGatewaySurfaceChanged {
        return cast(JSON.parse(json), r("HomeGatewaySurfaceChanged"));
    }

    public static homeGatewaySurfaceChangedToJson(value: HomeGatewaySurfaceChanged): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySurfaceChanged")), null, 2);
    }

    public static toHomeGatewaySurfaceClose(json: string): HomeGatewaySurfaceClose {
        return cast(JSON.parse(json), r("HomeGatewaySurfaceClose"));
    }

    public static homeGatewaySurfaceCloseToJson(value: HomeGatewaySurfaceClose): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySurfaceClose")), null, 2);
    }

    public static toHomeGatewaySurfaceOpen(json: string): HomeGatewaySurfaceOpen {
        return cast(JSON.parse(json), r("HomeGatewaySurfaceOpen"));
    }

    public static homeGatewaySurfaceOpenToJson(value: HomeGatewaySurfaceOpen): string {
        return JSON.stringify(uncast(value, r("HomeGatewaySurfaceOpen")), null, 2);
    }

    public static toHomeGatewayUnserved(json: string): HomeGatewayUnserved {
        return cast(JSON.parse(json), r("HomeGatewayUnserved"));
    }

    public static homeGatewayUnservedToJson(value: HomeGatewayUnserved): string {
        return JSON.stringify(uncast(value, r("HomeGatewayUnserved")), null, 2);
    }

    public static toHomeGatewayWaitCondition(json: string): HomeGatewayWaitCondition {
        return cast(JSON.parse(json), r("HomeGatewayWaitCondition"));
    }

    public static homeGatewayWaitConditionToJson(value: HomeGatewayWaitCondition): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWaitCondition")), null, 2);
    }

    public static toHomeGatewayWaitConditionKind(json: string): HomeGatewayWaitConditionKind {
        return cast(JSON.parse(json), r("HomeGatewayWaitConditionKind"));
    }

    public static homeGatewayWaitConditionKindToJson(value: HomeGatewayWaitConditionKind): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWaitConditionKind")), null, 2);
    }

    public static toHomeGatewayWaitEnd(json: string): HomeGatewayWaitEnd {
        return cast(JSON.parse(json), r("HomeGatewayWaitEnd"));
    }

    public static homeGatewayWaitEndToJson(value: HomeGatewayWaitEnd): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWaitEnd")), null, 2);
    }

    public static toHomeGatewayWaitEndCause(json: string): HomeGatewayWaitEndCause {
        return cast(JSON.parse(json), r("HomeGatewayWaitEndCause"));
    }

    public static homeGatewayWaitEndCauseToJson(value: HomeGatewayWaitEndCause): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWaitEndCause")), null, 2);
    }

    public static toHomeGatewayWaitWakes(json: string): HomeGatewayWaitWakes {
        return cast(JSON.parse(json), r("HomeGatewayWaitWakes"));
    }

    public static homeGatewayWaitWakesToJson(value: HomeGatewayWaitWakes): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWaitWakes")), null, 2);
    }

    public static toHomeGatewayWakeCheck(json: string): HomeGatewayWakeCheck {
        return cast(JSON.parse(json), r("HomeGatewayWakeCheck"));
    }

    public static homeGatewayWakeCheckToJson(value: HomeGatewayWakeCheck): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWakeCheck")), null, 2);
    }

    public static toHomeGatewayWakeCheckState(json: string): HomeGatewayWakeCheckState {
        return cast(JSON.parse(json), r("HomeGatewayWakeCheckState"));
    }

    public static homeGatewayWakeCheckStateToJson(value: HomeGatewayWakeCheckState): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWakeCheckState")), null, 2);
    }

    public static toHomeGatewayWelcome(json: string): HomeGatewayWelcome {
        return cast(JSON.parse(json), r("HomeGatewayWelcome"));
    }

    public static homeGatewayWelcomeToJson(value: HomeGatewayWelcome): string {
        return JSON.stringify(uncast(value, r("HomeGatewayWelcome")), null, 2);
    }

    public static toSubmitPrompt(json: string): SubmitPrompt {
        return cast(JSON.parse(json), r("SubmitPrompt"));
    }

    public static submitPromptToJson(value: SubmitPrompt): string {
        return JSON.stringify(uncast(value, r("SubmitPrompt")), null, 2);
    }

    public static toSubmitResult(json: string): SubmitResult {
        return cast(JSON.parse(json), r("SubmitResult"));
    }

    public static submitResultToJson(value: SubmitResult): string {
        return JSON.stringify(uncast(value, r("SubmitResult")), null, 2);
    }

    public static toTerminalAttach(json: string): TerminalAttach {
        return cast(JSON.parse(json), r("TerminalAttach"));
    }

    public static terminalAttachToJson(value: TerminalAttach): string {
        return JSON.stringify(uncast(value, r("TerminalAttach")), null, 2);
    }

    public static toTerminalCredit(json: string): TerminalCredit {
        return cast(JSON.parse(json), r("TerminalCredit"));
    }

    public static terminalCreditToJson(value: TerminalCredit): string {
        return JSON.stringify(uncast(value, r("TerminalCredit")), null, 2);
    }

    public static toTerminalDetach(json: string): TerminalDetach {
        return cast(JSON.parse(json), r("TerminalDetach"));
    }

    public static terminalDetachToJson(value: TerminalDetach): string {
        return JSON.stringify(uncast(value, r("TerminalDetach")), null, 2);
    }

    public static toTerminalEnded(json: string): TerminalEnded {
        return cast(JSON.parse(json), r("TerminalEnded"));
    }

    public static terminalEndedToJson(value: TerminalEnded): string {
        return JSON.stringify(uncast(value, r("TerminalEnded")), null, 2);
    }

    public static toTerminalError(json: string): TerminalError {
        return cast(JSON.parse(json), r("TerminalError"));
    }

    public static terminalErrorToJson(value: TerminalError): string {
        return JSON.stringify(uncast(value, r("TerminalError")), null, 2);
    }

    public static toTerminalFocus(json: string): TerminalFocus {
        return cast(JSON.parse(json), r("TerminalFocus"));
    }

    public static terminalFocusToJson(value: TerminalFocus): string {
        return JSON.stringify(uncast(value, r("TerminalFocus")), null, 2);
    }

    public static toTerminalInput(json: string): TerminalInput {
        return cast(JSON.parse(json), r("TerminalInput"));
    }

    public static terminalInputToJson(value: TerminalInput): string {
        return JSON.stringify(uncast(value, r("TerminalInput")), null, 2);
    }

    public static toTerminalResize(json: string): TerminalResize {
        return cast(JSON.parse(json), r("TerminalResize"));
    }

    public static terminalResizeToJson(value: TerminalResize): string {
        return JSON.stringify(uncast(value, r("TerminalResize")), null, 2);
    }

    public static toTerminalResized(json: string): TerminalResized {
        return cast(JSON.parse(json), r("TerminalResized"));
    }

    public static terminalResizedToJson(value: TerminalResized): string {
        return JSON.stringify(uncast(value, r("TerminalResized")), null, 2);
    }

    public static toTerminalScreen(json: string): TerminalScreen {
        return cast(JSON.parse(json), r("TerminalScreen"));
    }

    public static terminalScreenToJson(value: TerminalScreen): string {
        return JSON.stringify(uncast(value, r("TerminalScreen")), null, 2);
    }
}

function invalidValue(typ: any, val: any, key: any, parent: any = ''): never {
    const prettyTyp = prettyTypeName(typ);
    const parentText = parent ? ` on ${parent}` : '';
    const keyText = key ? ` for key "${key}"` : '';
    throw Error(`Invalid value${keyText}${parentText}. Expected ${prettyTyp} but got ${JSON.stringify(val)}`);
}

function prettyTypeName(typ: any): string {
    if (Array.isArray(typ)) {
        if (typ.length === 2 && typ[0] === undefined) {
            return `an optional ${prettyTypeName(typ[1])}`;
        } else {
            return `one of [${typ.map(a => { return prettyTypeName(a); }).join(", ")}]`;
        }
    } else if (typeof typ === "object" && typ.literal !== undefined) {
        return typ.literal;
    } else {
        return typeof typ;
    }
}

function jsonToJSProps(typ: any): any {
    if (typ.jsonToJS === undefined) {
        const map: any = {};
        typ.props.forEach((p: any) => map[p.json] = { key: p.js, typ: p.typ });
        typ.jsonToJS = map;
    }
    return typ.jsonToJS;
}

function jsToJSONProps(typ: any): any {
    if (typ.jsToJSON === undefined) {
        const map: any = {};
        typ.props.forEach((p: any) => map[p.js] = { key: p.json, typ: p.typ });
        typ.jsToJSON = map;
    }
    return typ.jsToJSON;
}

function transform(val: any, typ: any, getProps: any, key: any = '', parent: any = ''): any {
    function transformPrimitive(typ: string, val: any): any {
        if (typeof typ === typeof val) return val;
        return invalidValue(typ, val, key, parent);
    }

    function transformUnion(typs: any[], val: any): any {
        // val must validate against one typ in typs
        const l = typs.length;
        for (let i = 0; i < l; i++) {
            const typ = typs[i];
            try {
                return transform(val, typ, getProps);
            } catch (_) {}
        }
        return invalidValue(typs, val, key, parent);
    }

    function transformEnum(cases: string[], val: any): any {
        if (cases.indexOf(val) !== -1) return val;
        return invalidValue(cases.map(a => { return l(a); }), val, key, parent);
    }

    function transformArray(typ: any, val: any): any {
        // val must be an array with no invalid elements
        if (!Array.isArray(val)) return invalidValue(l("array"), val, key, parent);
        return val.map(el => transform(el, typ, getProps));
    }

    function transformDate(val: any): any {
        if (val === null) {
            return null;
        }
        const d = new Date(val);
        if (isNaN(d.valueOf())) {
            return invalidValue(l("Date"), val, key, parent);
        }
        return d;
    }

    function transformObject(props: { [k: string]: any }, additional: any, val: any): any {
        if (val === null || typeof val !== "object" || Array.isArray(val)) {
            return invalidValue(l(ref || "object"), val, key, parent);
        }
        const result: any = {};
        Object.getOwnPropertyNames(props).forEach(key => {
            const prop = props[key];
            const v = Object.prototype.hasOwnProperty.call(val, key) ? val[key] : undefined;
            result[prop.key] = transform(v, prop.typ, getProps, key, ref);
        });
        Object.getOwnPropertyNames(val).forEach(key => {
            if (!Object.prototype.hasOwnProperty.call(props, key)) {
                result[key] = transform(val[key], additional, getProps, key, ref);
            }
        });
        return result;
    }

    if (typ === "any") return val;
    if (typ === null) {
        if (val === null) return val;
        return invalidValue(typ, val, key, parent);
    }
    if (typ === false) return invalidValue(typ, val, key, parent);
    let ref: any = undefined;
    while (typeof typ === "object" && typ.ref !== undefined) {
        ref = typ.ref;
        typ = typeMap[typ.ref];
    }
    if (Array.isArray(typ)) return transformEnum(typ, val);
    if (typeof typ === "object") {
        return typ.hasOwnProperty("unionMembers") ? transformUnion(typ.unionMembers, val)
            : typ.hasOwnProperty("arrayItems")    ? transformArray(typ.arrayItems, val)
            : typ.hasOwnProperty("props")         ? transformObject(getProps(typ), typ.additional, val)
            : invalidValue(typ, val, key, parent);
    }
    // Numbers can be parsed by Date but shouldn't be.
    if (typ === Date && typeof val !== "number") return transformDate(val);
    return transformPrimitive(typ, val);
}

function cast<T>(val: any, typ: any): T {
    return transform(val, typ, jsonToJSProps);
}

function uncast<T>(val: T, typ: any): any {
    return transform(val, typ, jsToJSONProps);
}

function l(typ: any) {
    return { literal: typ };
}

function a(typ: any) {
    return { arrayItems: typ };
}

function u(...typs: any[]) {
    return { unionMembers: typs };
}

function o(props: any[], additional: any) {
    return { props, additional };
}

function m(additional: any) {
    return { props: [], additional };
}

function r(name: string) {
    return { ref: name };
}

const typeMap: any = {
    "HomeGatewayApprovalRule": o([
        { json: "id", js: "id", typ: "" },
        { json: "made_at", js: "made_at", typ: Date },
        { json: "made_in", js: "made_in", typ: "" },
        { json: "pattern", js: "pattern", typ: "" },
        { json: "scope", js: "scope", typ: r("HomeGatewayApprovalRuleScope") },
        { json: "tool", js: "tool", typ: "" },
    ], "any"),
    "HomeGatewayApprovalRuleRevoke": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayApprovalRuleRevokeCmd") },
        { json: "id", js: "id", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayApprovalRules": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayApprovalRulesCmd") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayArtifactBox": o([
        { json: "height", js: "height", typ: 0 },
        { json: "width", js: "width", typ: 0 },
        { json: "x", js: "x", typ: 0 },
        { json: "y", js: "y", typ: 0 },
    ], "any"),
    "HomeGatewayArtifactChanged": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayArtifactChangedEvent") },
        { json: "receiver", js: "receiver", typ: u(undefined, true) },
        { json: "version", js: "version", typ: 0 },
        { json: "withdrawn", js: "withdrawn", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayArtifactChunk": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayArtifactChunkEvent") },
        { json: "offset", js: "offset", typ: 0 },
        { json: "policy", js: "policy", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "sha256", js: "sha256", typ: "" },
        { json: "size", js: "size", typ: 0 },
        { json: "version", js: "version", typ: 0 },
        { json: "width", js: "width", typ: u(undefined, 0) },
    ], "any"),
    "HomeGatewayArtifactClose": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayArtifactCloseCmd") },
    ], "any"),
    "HomeGatewayArtifactComment": o([
        { json: "box", js: "box", typ: r("Box") },
        { json: "path", js: "path", typ: "" },
        { json: "text", js: "text", typ: "" },
        { json: "version", js: "version", typ: 0 },
        { json: "words", js: "words", typ: "" },
    ], "any"),
    "Box": o([
        { json: "height", js: "height", typ: 0 },
        { json: "width", js: "width", typ: 0 },
        { json: "x", js: "x", typ: 0 },
        { json: "y", js: "y", typ: 0 },
    ], "any"),
    "HomeGatewayArtifactCommentCommand": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayArtifactCommentCommandCmd") },
        { json: "comments", js: "comments", typ: a(r("CommentElement")) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "window", js: "window", typ: r("Window") },
    ], "any"),
    "CommentElement": o([
        { json: "box", js: "box", typ: r("Box") },
        { json: "path", js: "path", typ: "" },
        { json: "text", js: "text", typ: "" },
        { json: "version", js: "version", typ: 0 },
        { json: "words", js: "words", typ: "" },
    ], "any"),
    "Window": o([
        { json: "height", js: "height", typ: 0 },
        { json: "width", js: "width", typ: 0 },
    ], "any"),
    "HomeGatewayArtifactCommentResult": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayArtifactCommentResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayArtifactError": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayArtifactErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayArtifactGet": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayArtifactGetCmd") },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "version", js: "version", typ: u(undefined, 0) },
    ], "any"),
    "HomeGatewayArtifactOpen": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayArtifactOpenCmd") },
    ], "any"),
    "HomeGatewayArtifactWindow": o([
        { json: "height", js: "height", typ: 0 },
        { json: "width", js: "width", typ: 0 },
    ], "any"),
    "HomeGatewayAsk": o([
        { json: "bot", js: "bot", typ: u(undefined, "") },
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "command_blocks", js: "command_blocks", typ: u(undefined, a(r("CommandBlockElement"))) },
        { json: "commands", js: "commands", typ: u(undefined, a(r("CommandElement"))) },
        { json: "created_at", js: "created_at", typ: Date },
        { json: "crew_member", js: "crew_member", typ: u(undefined, "") },
        { json: "files", js: "files", typ: u(undefined, a(r("CommandElement"))) },
        { json: "id", js: "id", typ: "" },
        { json: "max_frame_bytes", js: "max_frame_bytes", typ: u(undefined, 0) },
        { json: "parts", js: "parts", typ: a(r("PartElement")) },
        { json: "re", js: "re", typ: u(undefined, r("Re")) },
        { json: "reply", js: "reply", typ: u(undefined, r("Reply")) },
        { json: "routine", js: "routine", typ: u(undefined, "") },
        { json: "runs_at", js: "runs_at", typ: u(undefined, r("RunsAt")) },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
        { json: "seed_slug", js: "seed_slug", typ: u(undefined, "") },
        { json: "seed_title", js: "seed_title", typ: u(undefined, "") },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "stranded", js: "stranded", typ: u(undefined, true) },
        { json: "subject", js: "subject", typ: "" },
        { json: "too_large_bytes", js: "too_large_bytes", typ: u(undefined, 0) },
        { json: "views", js: "views", typ: u(undefined, a("")) },
    ], "any"),
    "CommandBlockElement": o([
        { json: "file", js: "file", typ: u(undefined, "") },
        { json: "index", js: "index", typ: 0 },
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
        { json: "runs", js: "runs", typ: u(undefined, a(r("RunElement"))) },
        { json: "shell", js: "shell", typ: u(undefined, "") },
        { json: "tail", js: "tail", typ: u(undefined, true) },
    ], "any"),
    "RunElement": o([
        { json: "duration_ms", js: "duration_ms", typ: u(undefined, 0) },
        { json: "exit_code", js: "exit_code", typ: u(undefined, 0) },
        { json: "machine", js: "machine", typ: "" },
        { json: "run", js: "run", typ: 0 },
        { json: "state", js: "state", typ: r("HomeGatewayAskCommandRunState") },
        { json: "why", js: "why", typ: u(undefined, "") },
    ], "any"),
    "CommandElement": o([
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "PartElement": o([
        { json: "amended_at", js: "amended_at", typ: u(undefined, Date) },
        { json: "markdown", js: "markdown", typ: u(undefined, "") },
        { json: "question", js: "question", typ: u(undefined, r("Question")) },
    ], "any"),
    "Question": o([
        { json: "choices", js: "choices", typ: a(r("ChoiceElement")) },
        { json: "context", js: "context", typ: u(undefined, "") },
        { json: "default", js: "default", typ: u(undefined, r("Default")) },
        { json: "key", js: "key", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayAskQuestionKind") },
        { json: "number", js: "number", typ: u(undefined, r("Number")) },
        { json: "prompt", js: "prompt", typ: "" },
        { json: "recommended", js: "recommended", typ: u(undefined, "") },
        { json: "when", js: "when", typ: u(undefined, a(r("WhenElement"))) },
    ], "any"),
    "ChoiceElement": o([
        { json: "description", js: "description", typ: u(undefined, "") },
        { json: "label", js: "label", typ: "" },
    ], "any"),
    "Default": o([
        { json: "choice", js: "choice", typ: "" },
        { json: "due_at", js: "due_at", typ: Date },
    ], "any"),
    "Number": o([
        { json: "integer", js: "integer", typ: u(undefined, true) },
        { json: "max", js: "max", typ: u(undefined, 3.14) },
        { json: "min", js: "min", typ: u(undefined, 3.14) },
    ], "any"),
    "WhenElement": o([
        { json: "key", js: "key", typ: "" },
        { json: "op", js: "op", typ: r("HomeGatewayAskWhenOp") },
        { json: "value", js: "value", typ: "" },
    ], "any"),
    "Re": o([
        { json: "answer", js: "answer", typ: u(undefined, "") },
        { json: "answered_at", js: "answered_at", typ: u(undefined, Date) },
        { json: "answered_by", js: "answered_by", typ: u(undefined, "") },
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "subject", js: "subject", typ: u(undefined, "") },
    ], "any"),
    "Reply": o([
        { json: "answered_at", js: "answered_at", typ: Date },
        { json: "answers", js: "answers", typ: a(r("AnswerElement")) },
        { json: "attachment_names", js: "attachment_names", typ: u(undefined, a("")) },
        { json: "dismissed", js: "dismissed", typ: u(undefined, true) },
        { json: "note", js: "note", typ: u(undefined, "") },
    ], "any"),
    "AnswerElement": o([
        { json: "artifact", js: "artifact", typ: u(undefined, r("Artifact")) },
        { json: "attachment_names", js: "attachment_names", typ: u(undefined, a("")) },
        { json: "attachments", js: "attachments", typ: u(undefined, a("")) },
        { json: "condition", js: "condition", typ: u(undefined, "") },
        { json: "key", js: "key", typ: "" },
        { json: "other", js: "other", typ: u(undefined, "") },
        { json: "picked", js: "picked", typ: a("") },
        { json: "text", js: "text", typ: u(undefined, "") },
    ], "any"),
    "Artifact": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "RunsAt": o([
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
    ], "any"),
    "HomeGatewayAskAnswer": o([
        { json: "artifact", js: "artifact", typ: u(undefined, r("Artifact")) },
        { json: "attachment_names", js: "attachment_names", typ: u(undefined, a("")) },
        { json: "attachments", js: "attachments", typ: u(undefined, a("")) },
        { json: "condition", js: "condition", typ: u(undefined, "") },
        { json: "key", js: "key", typ: "" },
        { json: "other", js: "other", typ: u(undefined, "") },
        { json: "picked", js: "picked", typ: a("") },
        { json: "text", js: "text", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayAskAnswerArtifact": o([
        { json: "artifact_id", js: "artifact_id", typ: "" },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "HomeGatewayAskAnswerCommand": o([
        { json: "answers", js: "answers", typ: a(r("AnswerElement")) },
        { json: "artifacts_seen", js: "artifacts_seen", typ: u(undefined, a(r("Artifact"))) },
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "attachments", js: "attachments", typ: u(undefined, a("")) },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAskAnswerCommandCmd") },
        { json: "note", js: "note", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "to_chief", js: "to_chief", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayAskAnswerResult": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAskAnswerResultEvent") },
        { json: "gone", js: "gone", typ: u(undefined, true) },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAskChoice": o([
        { json: "description", js: "description", typ: u(undefined, "") },
        { json: "label", js: "label", typ: "" },
    ], "any"),
    "HomeGatewayAskCommandBlock": o([
        { json: "file", js: "file", typ: u(undefined, "") },
        { json: "index", js: "index", typ: 0 },
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
        { json: "runs", js: "runs", typ: u(undefined, a(r("RunElement"))) },
        { json: "shell", js: "shell", typ: u(undefined, "") },
        { json: "tail", js: "tail", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayAskCommandOpen": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAskCommandOpenCmd") },
        { json: "cols", js: "cols", typ: 0 },
        { json: "index", js: "index", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "rows", js: "rows", typ: 0 },
    ], "any"),
    "HomeGatewayAskCommandOpenResult": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAskCommandOpenResultEvent") },
        { json: "index", js: "index", typ: 0 },
        { json: "machine", js: "machine", typ: u(undefined, "") },
        { json: "path", js: "path", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "shown", js: "shown", typ: u(undefined, true) },
        { json: "terminal_id", js: "terminal_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayAskCommandRun": o([
        { json: "duration_ms", js: "duration_ms", typ: u(undefined, 0) },
        { json: "exit_code", js: "exit_code", typ: u(undefined, 0) },
        { json: "machine", js: "machine", typ: "" },
        { json: "run", js: "run", typ: 0 },
        { json: "state", js: "state", typ: r("HomeGatewayAskCommandRunState") },
        { json: "why", js: "why", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayAskDefault": o([
        { json: "choice", js: "choice", typ: "" },
        { json: "due_at", js: "due_at", typ: Date },
    ], "any"),
    "HomeGatewayAskDismissCommand": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAskDismissCommandCmd") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAskDismissResult": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAskDismissResultEvent") },
        { json: "gone", js: "gone", typ: u(undefined, true) },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAskEvent": o([
        { json: "ask", js: "ask", typ: r("Ask") },
        { json: "event", js: "event", typ: r("HomeGatewayAskEventEvent") },
    ], "any"),
    "Ask": o([
        { json: "bot", js: "bot", typ: u(undefined, "") },
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "command_blocks", js: "command_blocks", typ: u(undefined, a(r("CommandBlockElement"))) },
        { json: "commands", js: "commands", typ: u(undefined, a(r("CommandElement"))) },
        { json: "created_at", js: "created_at", typ: Date },
        { json: "crew_member", js: "crew_member", typ: u(undefined, "") },
        { json: "files", js: "files", typ: u(undefined, a(r("CommandElement"))) },
        { json: "id", js: "id", typ: "" },
        { json: "max_frame_bytes", js: "max_frame_bytes", typ: u(undefined, 0) },
        { json: "parts", js: "parts", typ: a(r("PartElement")) },
        { json: "re", js: "re", typ: u(undefined, r("Re")) },
        { json: "reply", js: "reply", typ: u(undefined, r("Reply")) },
        { json: "routine", js: "routine", typ: u(undefined, "") },
        { json: "runs_at", js: "runs_at", typ: u(undefined, r("RunsAt")) },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
        { json: "seed_slug", js: "seed_slug", typ: u(undefined, "") },
        { json: "seed_title", js: "seed_title", typ: u(undefined, "") },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "stranded", js: "stranded", typ: u(undefined, true) },
        { json: "subject", js: "subject", typ: "" },
        { json: "too_large_bytes", js: "too_large_bytes", typ: u(undefined, 0) },
        { json: "views", js: "views", typ: u(undefined, a("")) },
    ], "any"),
    "HomeGatewayAskFile": o([
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayAskImage": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAskImageCmd") },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "src", js: "src", typ: "" },
    ], "any"),
    "HomeGatewayAskImageChunk": o([
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayAskImageChunkEvent") },
        { json: "mime_type", js: "mime_type", typ: "" },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "size", js: "size", typ: 0 },
    ], "any"),
    "HomeGatewayAskImageError": o([
        { json: "event", js: "event", typ: r("HomeGatewayAskImageErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAskNumberSpec": o([
        { json: "integer", js: "integer", typ: u(undefined, true) },
        { json: "max", js: "max", typ: u(undefined, 3.14) },
        { json: "min", js: "min", typ: u(undefined, 3.14) },
    ], "any"),
    "HomeGatewayAskPart": o([
        { json: "amended_at", js: "amended_at", typ: u(undefined, Date) },
        { json: "markdown", js: "markdown", typ: u(undefined, "") },
        { json: "question", js: "question", typ: u(undefined, r("Question")) },
    ], "any"),
    "HomeGatewayAskPlace": o([
        { json: "machine", js: "machine", typ: "" },
        { json: "path", js: "path", typ: "" },
    ], "any"),
    "HomeGatewayAskQuestion": o([
        { json: "choices", js: "choices", typ: a(r("ChoiceElement")) },
        { json: "context", js: "context", typ: u(undefined, "") },
        { json: "default", js: "default", typ: u(undefined, r("Default")) },
        { json: "key", js: "key", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayAskQuestionKind") },
        { json: "number", js: "number", typ: u(undefined, r("Number")) },
        { json: "prompt", js: "prompt", typ: "" },
        { json: "recommended", js: "recommended", typ: u(undefined, "") },
        { json: "when", js: "when", typ: u(undefined, a(r("WhenElement"))) },
    ], "any"),
    "HomeGatewayAskReply": o([
        { json: "answered_at", js: "answered_at", typ: Date },
        { json: "answers", js: "answers", typ: a(r("AnswerElement")) },
        { json: "attachment_names", js: "attachment_names", typ: u(undefined, a("")) },
        { json: "dismissed", js: "dismissed", typ: u(undefined, true) },
        { json: "note", js: "note", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayAskSeedMentions": o([
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAskSeedMentionsCmd") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAskSeedMentionsResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAskSeedMentionsResultEvent") },
        { json: "mentions", js: "mentions", typ: a(r("MentionElement")) },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "MentionElement": o([
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayAskThread": o([
        { json: "answer", js: "answer", typ: u(undefined, "") },
        { json: "answered_at", js: "answered_at", typ: u(undefined, Date) },
        { json: "answered_by", js: "answered_by", typ: u(undefined, "") },
        { json: "ask_id", js: "ask_id", typ: "" },
        { json: "subject", js: "subject", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayAskWhen": o([
        { json: "key", js: "key", typ: "" },
        { json: "op", js: "op", typ: r("HomeGatewayAskWhenOp") },
        { json: "value", js: "value", typ: "" },
    ], "any"),
    "HomeGatewayAsks": o([
        { json: "event", js: "event", typ: r("HomeGatewayAsksEvent") },
        { json: "ids", js: "ids", typ: a("") },
    ], "any"),
    "HomeGatewayAttachmentDiscard": o([
        { json: "attachment_id", js: "attachment_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAttachmentDiscardCmd") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAttachmentDiscardResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAttachmentDiscardResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayAttachmentOwner": o([
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayAttachmentOwnerKind") },
    ], "any"),
    "HomeGatewayAttachmentPut": o([
        { json: "attachment_id", js: "attachment_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayAttachmentPutCmd") },
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "is_last", js: "is_last", typ: true },
        { json: "name", js: "name", typ: "" },
        { json: "offset", js: "offset", typ: 0 },
        { json: "owner", js: "owner", typ: r("Owner") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "Owner": o([
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayAttachmentOwnerKind") },
    ], "any"),
    "HomeGatewayAttachmentPutResult": o([
        { json: "bytes", js: "bytes", typ: u(undefined, 0) },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayAttachmentPutResultEvent") },
        { json: "height", js: "height", typ: u(undefined, 0) },
        { json: "media_type", js: "media_type", typ: u(undefined, "") },
        { json: "next_offset", js: "next_offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "width", js: "width", typ: u(undefined, 0) },
    ], "any"),
    "HomeGatewayAttnData": o([
        { json: "changes", js: "changes", typ: a(r("ChangeElement")) },
        { json: "event", js: "event", typ: r("HomeGatewayAttnDataEvent") },
    ], "any"),
    "ChangeElement": o([
        { json: "path", js: "path", typ: a("") },
        { json: "value", js: "value", typ: u(undefined, "any") },
        { json: "withheld", js: "withheld", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayCardConfirm": o([
        { json: "lead", js: "lead", typ: "" },
        { json: "title", js: "title", typ: "" },
        { json: "yes", js: "yes", typ: "" },
    ], "any"),
    "HomeGatewayCardOpens": o([
        { json: "session", js: "session", typ: u(undefined, "") },
        { json: "url", js: "url", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayCardScreen": o([
        { json: "name", js: "name", typ: "" },
        { json: "script", js: "script", typ: u(undefined, "") },
        { json: "surface", js: "surface", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayCardSource": o([
        { json: "files", js: "files", typ: m("") },
        { json: "local_data", js: "local_data", typ: u(undefined, a(r("LocalDatumElement"))) },
        { json: "screens", js: "screens", typ: a(r("ScreenElement")) },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "LocalDatumElement": o([
        { json: "in", js: "in", typ: r("HomeGatewayModuleDataIn") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "ScreenElement": o([
        { json: "name", js: "name", typ: "" },
        { json: "script", js: "script", typ: u(undefined, "") },
        { json: "surface", js: "surface", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayCardUnwatch": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayCardUnwatchCmd") },
        { json: "module", js: "module", typ: "" },
    ], "any"),
    "HomeGatewayCardWatch": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayCardWatchCmd") },
        { json: "module", js: "module", typ: "" },
        { json: "subjects", js: "subjects", typ: u(undefined, a("any")) },
        { json: "wants", js: "wants", typ: u(undefined, a(a(""))) },
    ], "any"),
    "HomeGatewayChatAgent": o([
        { json: "id", js: "id", typ: "" },
        { json: "logo", js: "logo", typ: u(undefined, "") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "HomeGatewayChatApprove": o([
        { json: "call", js: "call", typ: "" },
        { json: "choice", js: "choice", typ: r("HomeGatewayChatApprovalChoice") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatApproveCmd") },
        { json: "patterns", js: "patterns", typ: u(undefined, a("")) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "words", js: "words", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayChatApproveResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayChatApproveResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayChatBackground": o([
        { json: "call", js: "call", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatBackgroundCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatBringBack": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatBringBackCmd") },
        { json: "go_back", js: "go_back", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatCallStop": o([
        { json: "call", js: "call", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatCallStopCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatContinue": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatContinueCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatDismissFailure": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatDismissFailureCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "target", js: "target", typ: u(undefined, r("HomeGatewayChatDismissTarget")) },
    ], "any"),
    "HomeGatewayChatDraft": o([
        { json: "generation", js: "generation", typ: 0 },
        { json: "pictures", js: "pictures", typ: a(r("PictureElement")) },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "PictureElement": o([
        { json: "height", js: "height", typ: 0 },
        { json: "id", js: "id", typ: "" },
        { json: "width", js: "width", typ: 0 },
    ], "any"),
    "HomeGatewayChatDraftChanged": o([
        { json: "draft", js: "draft", typ: r("Draft") },
        { json: "event", js: "event", typ: r("HomeGatewayChatDraftChangedEvent") },
    ], "any"),
    "Draft": o([
        { json: "generation", js: "generation", typ: 0 },
        { json: "pictures", js: "pictures", typ: a(r("PictureElement")) },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayChatDraftPicture": o([
        { json: "height", js: "height", typ: 0 },
        { json: "id", js: "id", typ: "" },
        { json: "width", js: "width", typ: 0 },
    ], "any"),
    "HomeGatewayChatDraftSave": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatDraftSaveCmd") },
        { json: "generation", js: "generation", typ: 0 },
        { json: "pictures", js: "pictures", typ: a("") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayChatDraftSaveResult": o([
        { json: "closed", js: "closed", typ: u(undefined, true) },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayChatDraftSaveResultEvent") },
        { json: "generation", js: "generation", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "stale", js: "stale", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayChatDrafts": o([
        { json: "drafts", js: "drafts", typ: a(r("Draft")) },
        { json: "event", js: "event", typ: r("HomeGatewayChatDraftsEvent") },
    ], "any"),
    "HomeGatewayChatFailure": o([
        { json: "details", js: "details", typ: u(undefined, "") },
        { json: "kind", js: "kind", typ: r("HomeGatewayChatFailureKind") },
        { json: "limit", js: "limit", typ: u(undefined, "") },
        { json: "model", js: "model", typ: u(undefined, "") },
        { json: "resets_at", js: "resets_at", typ: u(undefined, 0) },
        { json: "steps", js: "steps", typ: a(r("HomeGatewayChatFailureStep")) },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayChatFileBring": o([
        { json: "attachment_id", js: "attachment_id", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatFileBringCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatFileBringResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayChatFileBringResultEvent") },
        { json: "path", js: "path", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayChatFileDiff": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatFileDiffCmd") },
        { json: "path", js: "path", typ: "" },
        { json: "place", js: "place", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "restored", js: "restored", typ: u(undefined, 0) },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatModel": o([
        { json: "agent", js: "agent", typ: u(undefined, "") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatModelCmd") },
        { json: "effort", js: "effort", typ: u(undefined, "") },
        { json: "model", js: "model", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatModels": o([
        { json: "agent", js: "agent", typ: u(undefined, "") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatModelsCmd") },
        { json: "renew", js: "renew", typ: u(undefined, true) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatModelsResult": o([
        { json: "agent", js: "agent", typ: u(undefined, "") },
        { json: "agents", js: "agents", typ: u(undefined, a(r("AgentElement"))) },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayChatModelsResultEvent") },
        { json: "groups", js: "groups", typ: u(undefined, a(r("GroupElement"))) },
        { json: "machine", js: "machine", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "status", js: "status", typ: u(undefined, r("HomeGatewayChatAgentStatus")) },
    ], "any"),
    "AgentElement": o([
        { json: "id", js: "id", typ: "" },
        { json: "logo", js: "logo", typ: u(undefined, "") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "GroupElement": o([
        { json: "detail", js: "detail", typ: u(undefined, "") },
        { json: "models", js: "models", typ: a(r("ModelElement")) },
        { json: "name", js: "name", typ: u(undefined, "") },
        { json: "unusable", js: "unusable", typ: u(undefined, "") },
    ], "any"),
    "ModelElement": o([
        { json: "default_effort", js: "default_effort", typ: u(undefined, "") },
        { json: "efforts", js: "efforts", typ: a("") },
        { json: "id", js: "id", typ: "" },
        { json: "more", js: "more", typ: u(undefined, true) },
        { json: "name", js: "name", typ: "" },
        { json: "price", js: "price", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayChatNote": o([
        { json: "back_to", js: "back_to", typ: 0 },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatNoteCmd") },
        { json: "place", js: "place", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatPicture": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatPictureCmd") },
        { json: "offset", js: "offset", typ: 0 },
        { json: "picture_id", js: "picture_id", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatPictureChunk": o([
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayChatPictureChunkEvent") },
        { json: "mime_type", js: "mime_type", typ: "" },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "size", js: "size", typ: 0 },
    ], "any"),
    "HomeGatewayChatPictureError": o([
        { json: "event", js: "event", typ: r("HomeGatewayChatPictureErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayChatPointFiles": o([
        { json: "back_to", js: "back_to", typ: 0 },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatPointFilesCmd") },
        { json: "place", js: "place", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "restored", js: "restored", typ: u(undefined, 0) },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayChatResultEvent") },
        { json: "failure", js: "failure", typ: u(undefined, r("Failure")) },
        { json: "files", js: "files", typ: u(undefined, r("Files")) },
        { json: "note", js: "note", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "rules", js: "rules", typ: u(undefined, a(r("RuleElement"))) },
    ], "any"),
    "Failure": o([
        { json: "details", js: "details", typ: u(undefined, "") },
        { json: "kind", js: "kind", typ: r("HomeGatewayChatFailureKind") },
        { json: "limit", js: "limit", typ: u(undefined, "") },
        { json: "model", js: "model", typ: u(undefined, "") },
        { json: "resets_at", js: "resets_at", typ: u(undefined, 0) },
        { json: "steps", js: "steps", typ: a(r("HomeGatewayChatFailureStep")) },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "Files": o([
        { json: "added", js: "added", typ: 0 },
        { json: "changes", js: "changes", typ: 0 },
        { json: "left_out", js: "left_out", typ: 0 },
        { json: "removed", js: "removed", typ: 0 },
    ], "any"),
    "RuleElement": o([
        { json: "id", js: "id", typ: "" },
        { json: "made_at", js: "made_at", typ: Date },
        { json: "made_in", js: "made_in", typ: "" },
        { json: "pattern", js: "pattern", typ: "" },
        { json: "scope", js: "scope", typ: r("HomeGatewayApprovalRuleScope") },
        { json: "tool", js: "tool", typ: "" },
    ], "any"),
    "HomeGatewayChatRows": o([
        { json: "aside", js: "aside", typ: u(undefined, 0) },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatRowsCmd") },
        { json: "from", js: "from", typ: u(undefined, 0) },
        { json: "limit", js: "limit", typ: u(undefined, 0) },
        { json: "place", js: "place", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "to", js: "to", typ: u(undefined, 0) },
        { json: "waiting", js: "waiting", typ: u(undefined, true) },
        { json: "work", js: "work", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayChatRowsResult": o([
        { json: "error", js: "error", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayChatRowsResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayChatStop": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatStopCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "target", js: "target", typ: r("Target") },
    ], "any"),
    "Target": o([
        { json: "conversation", js: "conversation", typ: "" },
        { json: "entry", js: "entry", typ: 0 },
    ], "any"),
    "HomeGatewayChatStopTarget": o([
        { json: "conversation", js: "conversation", typ: "" },
        { json: "entry", js: "entry", typ: 0 },
    ], "any"),
    "HomeGatewayChatTree": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatTreeCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayChatWatch": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayChatWatchCmd") },
        { json: "courier", js: "courier", typ: "" },
        { json: "resume", js: "resume", typ: u(undefined, 0) },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayCheckTally": o([
        { json: "confirmed", js: "confirmed", typ: 0 },
        { json: "total", js: "total", typ: 0 },
    ], "any"),
    "HomeGatewayClosedDispatcher": o([
        { json: "agent", js: "agent", typ: "" },
        { json: "delegation_role", js: "delegation_role", typ: u(undefined, r("DelegationRole")) },
        { json: "dispatcher_session_id", js: "dispatcher_session_id", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "title", js: "title", typ: "" },
    ], "any"),
    "DelegationRole": o([
        { json: "builtin", js: "builtin", typ: u(undefined, "") },
        { json: "icon", js: "icon", typ: u(undefined, "") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "HomeGatewayClosedLogo": o([
        { json: "agent_logo", js: "agent_logo", typ: "" },
        { json: "id", js: "id", typ: "" },
    ], "any"),
    "HomeGatewayClosedWorker": o([
        { json: "id", js: "id", typ: "" },
        { json: "worker_seed", js: "worker_seed", typ: "" },
    ], "any"),
    "HomeGatewayCourierACK": o([
        { json: "applied", js: "applied", typ: 0 },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayCourierACKCmd") },
        { json: "courier", js: "courier", typ: "" },
    ], "any"),
    "HomeGatewayCourierClose": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayCourierCloseCmd") },
        { json: "courier", js: "courier", typ: "" },
    ], "any"),
    "HomeGatewayCourierEnded": o([
        { json: "courier", js: "courier", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayCourierEndedEvent") },
        { json: "outpost", js: "outpost", typ: u(undefined, "") },
        { json: "reason", js: "reason", typ: "" },
    ], "any"),
    "HomeGatewayCrewMemberBetweenSessions": o([
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "crew_member", js: "crew_member", typ: "" },
        { json: "crew_member_icon", js: "crew_member_icon", typ: u(undefined, "") },
        { json: "crew_member_icon_png", js: "crew_member_icon_png", typ: u(undefined, "") },
        { json: "crew_member_name", js: "crew_member_name", typ: "" },
    ], "any"),
    "HomeGatewayCrewStart": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayCrewStartCmd") },
        { json: "crew_member", js: "crew_member", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayCrewStartResult": o([
        { json: "crew_member", js: "crew_member", typ: "" },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayCrewStartResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayDataChange": o([
        { json: "path", js: "path", typ: a("") },
        { json: "value", js: "value", typ: u(undefined, "any") },
        { json: "withheld", js: "withheld", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayDelegationRole": o([
        { json: "builtin", js: "builtin", typ: u(undefined, "") },
        { json: "icon", js: "icon", typ: u(undefined, "") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "HomeGatewayFileChunk": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayFileChunkCmd") },
        { json: "file", js: "file", typ: "" },
        { json: "length", js: "length", typ: 0 },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayFileClose": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayFileCloseCmd") },
        { json: "file", js: "file", typ: "" },
    ], "any"),
    "HomeGatewayFileCommentCommand": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayFileCommentCommandCmd") },
        { json: "id", js: "id", typ: "" },
        { json: "is_passage_unique", js: "is_passage_unique", typ: u(undefined, true) },
        { json: "passage", js: "passage", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "shown_by", js: "shown_by", typ: r("ShownBy") },
        { json: "target", js: "target", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "ShownBy": o([
        { json: "ask_id", js: "ask_id", typ: u(undefined, "") },
        { json: "entry_id", js: "entry_id", typ: u(undefined, "") },
        { json: "module", js: "module", typ: u(undefined, "") },
        { json: "module_data", js: "module_data", typ: u(undefined, "") },
        { json: "notebook", js: "notebook", typ: u(undefined, "") },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
        { json: "session_id", js: "session_id", typ: u(undefined, "") },
        { json: "surface_id", js: "surface_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayFileCommentMessage": o([
        { json: "at", js: "at", typ: Date },
        { json: "by", js: "by", typ: "" },
        { json: "id", js: "id", typ: "" },
        { json: "is_user", js: "is_user", typ: true },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayFileCommentResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayFileCommentResultEvent") },
        { json: "is_on_file", js: "is_on_file", typ: true },
        { json: "is_on_passage", js: "is_on_passage", typ: true },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "sent_to", js: "sent_to", typ: a("") },
    ], "any"),
    "HomeGatewayFileCommentThread": o([
        { json: "id", js: "id", typ: "" },
        { json: "is_passage_gone", js: "is_passage_gone", typ: true },
        { json: "is_resolved", js: "is_resolved", typ: true },
        { json: "messages", js: "messages", typ: a(r("MessageElement")) },
        { json: "quote", js: "quote", typ: "" },
    ], "any"),
    "MessageElement": o([
        { json: "at", js: "at", typ: Date },
        { json: "by", js: "by", typ: "" },
        { json: "id", js: "id", typ: "" },
        { json: "is_user", js: "is_user", typ: true },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayFileComments": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayFileCommentsCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "shown_by", js: "shown_by", typ: r("ShownBy") },
        { json: "target", js: "target", typ: "" },
    ], "any"),
    "HomeGatewayFileCommentsResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayFileCommentsResultEvent") },
        { json: "goes_to", js: "goes_to", typ: a("") },
        { json: "no_receiver", js: "no_receiver", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "threads", js: "threads", typ: a(r("ThreadElement")) },
    ], "any"),
    "ThreadElement": o([
        { json: "id", js: "id", typ: "" },
        { json: "is_passage_gone", js: "is_passage_gone", typ: true },
        { json: "is_resolved", js: "is_resolved", typ: true },
        { json: "messages", js: "messages", typ: a(r("MessageElement")) },
        { json: "quote", js: "quote", typ: "" },
    ], "any"),
    "HomeGatewayFileError": o([
        { json: "event", js: "event", typ: r("HomeGatewayFileErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayFileOpen": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayFileOpenCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "shown_by", js: "shown_by", typ: r("ShownBy") },
        { json: "target", js: "target", typ: "" },
    ], "any"),
    "HomeGatewayFileOpened": o([
        { json: "bytes", js: "bytes", typ: 0 },
        { json: "copy_made_at", js: "copy_made_at", typ: u(undefined, Date) },
        { json: "event", js: "event", typ: r("HomeGatewayFileOpenedEvent") },
        { json: "file", js: "file", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayFileKind") },
        { json: "media_type", js: "media_type", typ: "" },
        { json: "name", js: "name", typ: "" },
        { json: "notebook_path", js: "notebook_path", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_path", js: "session_path", typ: u(undefined, "") },
        { json: "version", js: "version", typ: "" },
    ], "any"),
    "HomeGatewayFileShownBy": o([
        { json: "ask_id", js: "ask_id", typ: u(undefined, "") },
        { json: "entry_id", js: "entry_id", typ: u(undefined, "") },
        { json: "module", js: "module", typ: u(undefined, "") },
        { json: "module_data", js: "module_data", typ: u(undefined, "") },
        { json: "notebook", js: "notebook", typ: u(undefined, "") },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
        { json: "session_id", js: "session_id", typ: u(undefined, "") },
        { json: "surface_id", js: "surface_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayFoundSeed": o([
        { json: "agent", js: "agent", typ: u(undefined, "") },
        { json: "bed_id", js: "bed_id", typ: u(undefined, "") },
        { json: "closed_at", js: "closed_at", typ: u(undefined, "") },
        { json: "created_at", js: "created_at", typ: "" },
        { json: "id", js: "id", typ: "" },
        { json: "part_of", js: "part_of", typ: u(undefined, "") },
        { json: "pulse", js: "pulse", typ: u(undefined, "") },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "status", js: "status", typ: r("HomeGatewaySeedStatus") },
        { json: "step_slug", js: "step_slug", typ: "" },
        { json: "title", js: "title", typ: "" },
    ], "any"),
    "HomeGatewayGarden": o([
        { json: "event", js: "event", typ: r("HomeGatewayGardenEvent") },
        { json: "ids", js: "ids", typ: a("") },
    ], "any"),
    "HomeGatewayGardenSearch": o([
        { json: "after", js: "after", typ: u(undefined, "") },
        { json: "bed_id", js: "bed_id", typ: u(undefined, "") },
        { json: "closed", js: "closed", typ: u(undefined, true) },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayGardenSearchCmd") },
        { json: "first", js: "first", typ: u(undefined, 0) },
        { json: "ids", js: "ids", typ: u(undefined, a("")) },
        { json: "no_bed", js: "no_bed", typ: u(undefined, true) },
        { json: "no_plot", js: "no_plot", typ: u(undefined, true) },
        { json: "no_tender", js: "no_tender", typ: u(undefined, true) },
        { json: "plot_id", js: "plot_id", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "search", js: "search", typ: u(undefined, "") },
        { json: "tender_id", js: "tender_id", typ: u(undefined, "") },
        { json: "worker_of", js: "worker_of", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayGardenSearchResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayGardenSearchResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seeds", js: "seeds", typ: a(r("SeedElement")) },
        { json: "total", js: "total", typ: 0 },
    ], "any"),
    "SeedElement": o([
        { json: "agent", js: "agent", typ: u(undefined, "") },
        { json: "bed_id", js: "bed_id", typ: u(undefined, "") },
        { json: "closed_at", js: "closed_at", typ: u(undefined, "") },
        { json: "created_at", js: "created_at", typ: "" },
        { json: "id", js: "id", typ: "" },
        { json: "part_of", js: "part_of", typ: u(undefined, "") },
        { json: "pulse", js: "pulse", typ: u(undefined, "") },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "status", js: "status", typ: r("HomeGatewaySeedStatus") },
        { json: "step_slug", js: "step_slug", typ: "" },
        { json: "title", js: "title", typ: "" },
    ], "any"),
    "HomeGatewayGardenSeeds": o([
        { json: "event", js: "event", typ: r("HomeGatewayGardenSeedsEvent") },
        { json: "seeds", js: "seeds", typ: a(r("Seed")) },
    ], "any"),
    "Seed": o([
        { json: "checks", js: "checks", typ: u(undefined, r("Checks")) },
        { json: "claimed", js: "claimed", typ: true },
        { json: "id", js: "id", typ: "" },
        { json: "plot_id", js: "plot_id", typ: u(undefined, "") },
        { json: "progress", js: "progress", typ: u(undefined, r("Progress")) },
        { json: "ready", js: "ready", typ: true },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "slug", js: "slug", typ: "" },
        { json: "state_changed_at", js: "state_changed_at", typ: Date },
        { json: "status", js: "status", typ: r("HomeGatewaySeedStatus") },
        { json: "tender", js: "tender", typ: u(undefined, "") },
        { json: "title", js: "title", typ: "" },
        { json: "wait", js: "wait", typ: u(undefined, r("Wait")) },
        { json: "waits_for", js: "waits_for", typ: a("") },
    ], "any"),
    "Checks": o([
        { json: "confirmed", js: "confirmed", typ: 0 },
        { json: "total", js: "total", typ: 0 },
    ], "any"),
    "Progress": o([
        { json: "blocked", js: "blocked", typ: 0 },
        { json: "done", js: "done", typ: 0 },
        { json: "growing", js: "growing", typ: 0 },
        { json: "parked", js: "parked", typ: 0 },
        { json: "ready", js: "ready", typ: 0 },
        { json: "total", js: "total", typ: 0 },
        { json: "withered", js: "withered", typ: 0 },
    ], "any"),
    "Wait": o([
        { json: "check", js: "check", typ: u(undefined, r("Check")) },
        { json: "conditions", js: "conditions", typ: a(r("ConditionElement")) },
        { json: "deadline", js: "deadline", typ: Date },
        { json: "ended", js: "ended", typ: u(undefined, r("Ended")) },
        { json: "note", js: "note", typ: "" },
        { json: "resume_blocked", js: "resume_blocked", typ: u(undefined, "") },
        { json: "tender_session", js: "tender_session", typ: u(undefined, "") },
        { json: "wakes", js: "wakes", typ: r("HomeGatewayWaitWakes") },
    ], "any"),
    "Check": o([
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "state", js: "state", typ: r("HomeGatewayWakeCheckState") },
    ], "any"),
    "ConditionElement": o([
        { json: "kind", js: "kind", typ: r("HomeGatewayWaitConditionKind") },
        { json: "target", js: "target", typ: "" },
    ], "any"),
    "Ended": o([
        { json: "at", js: "at", typ: Date },
        { json: "cause", js: "cause", typ: r("HomeGatewayWaitEndCause") },
        { json: "detail", js: "detail", typ: u(undefined, "") },
        { json: "woke", js: "woke", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayHarnessLogo": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayHarnessLogoCmd") },
        { json: "hash", js: "hash", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayHarnessLogoResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayHarnessLogoResultEvent") },
        { json: "hash", js: "hash", typ: "" },
        { json: "png_base64", js: "png_base64", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayHello": o([
        { json: "api", js: "api", typ: 0 },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayHelloCmd") },
        { json: "device_id", js: "device_id", typ: "" },
    ], "any"),
    "HomeGatewayLaunch": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "step", js: "step", typ: "" },
    ], "any"),
    "HomeGatewayModel": o([
        { json: "default_effort", js: "default_effort", typ: u(undefined, "") },
        { json: "efforts", js: "efforts", typ: a("") },
        { json: "id", js: "id", typ: "" },
        { json: "more", js: "more", typ: u(undefined, true) },
        { json: "name", js: "name", typ: "" },
        { json: "price", js: "price", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayModelGroup": o([
        { json: "detail", js: "detail", typ: u(undefined, "") },
        { json: "models", js: "models", typ: a(r("ModelElement")) },
        { json: "name", js: "name", typ: u(undefined, "") },
        { json: "unusable", js: "unusable", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayModule": o([
        { json: "files", js: "files", typ: m("") },
        { json: "local_data", js: "local_data", typ: u(undefined, a(r("LocalDatumElement"))) },
        { json: "name", js: "name", typ: "" },
        { json: "screens", js: "screens", typ: a(r("ScreenObject")) },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "ScreenObject": o([
        { json: "name", js: "name", typ: "" },
        { json: "place", js: "place", typ: "" },
        { json: "script", js: "script", typ: "" },
    ], "any"),
    "HomeGatewayModuleChanged": o([
        { json: "changes", js: "changes", typ: a(r("ChangeElement")) },
        { json: "event", js: "event", typ: r("HomeGatewayModuleChangedEvent") },
        { json: "gone", js: "gone", typ: u(undefined, true) },
        { json: "module", js: "module", typ: "" },
        { json: "reset", js: "reset", typ: true },
        { json: "source", js: "source", typ: u(undefined, r("Source")) },
    ], "any"),
    "Source": o([
        { json: "files", js: "files", typ: m("") },
        { json: "local_data", js: "local_data", typ: u(undefined, a(r("LocalDatumElement"))) },
        { json: "screens", js: "screens", typ: a(r("ScreenElement")) },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "HomeGatewayModuleLocalData": o([
        { json: "in", js: "in", typ: r("HomeGatewayModuleDataIn") },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "HomeGatewayModuleResult": o([
        { json: "confirm", js: "confirm", typ: u(undefined, r("Confirm")) },
        { json: "event", js: "event", typ: r("HomeGatewayModuleResultEvent") },
        { json: "opens", js: "opens", typ: u(undefined, r("Opens")) },
        { json: "outcome", js: "outcome", typ: u(undefined, r("HomeGatewayActionOutcome")) },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "result", js: "result", typ: u(undefined, "any") },
    ], "any"),
    "Confirm": o([
        { json: "lead", js: "lead", typ: "" },
        { json: "title", js: "title", typ: "" },
        { json: "yes", js: "yes", typ: "" },
    ], "any"),
    "Opens": o([
        { json: "session", js: "session", typ: u(undefined, "") },
        { json: "url", js: "url", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayModuleRun": o([
        { json: "args", js: "args", typ: m("any") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewayModuleRunCmd") },
        { json: "command", js: "command", typ: "" },
        { json: "confirmed", js: "confirmed", typ: u(undefined, true) },
        { json: "module", js: "module", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "run_id", js: "run_id", typ: "" },
        { json: "unprompted", js: "unprompted", typ: u(undefined, true) },
    ], "any"),
    "HomeGatewayModuleScreen": o([
        { json: "name", js: "name", typ: "" },
        { json: "place", js: "place", typ: "" },
        { json: "script", js: "script", typ: "" },
    ], "any"),
    "HomeGatewayModuleSources": o([
        { json: "event", js: "event", typ: r("HomeGatewayModuleSourcesEvent") },
        { json: "modules", js: "modules", typ: a(r("ModuleElement")) },
    ], "any"),
    "ModuleElement": o([
        { json: "files", js: "files", typ: m("") },
        { json: "local_data", js: "local_data", typ: u(undefined, a(r("LocalDatumElement"))) },
        { json: "name", js: "name", typ: "" },
        { json: "screens", js: "screens", typ: a(r("ScreenObject")) },
        { json: "version", js: "version", typ: 0 },
    ], "any"),
    "HomeGatewayModuleWrite": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayModuleWriteCmd") },
        { json: "module", js: "module", typ: "" },
        { json: "path", js: "path", typ: a("") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "value", js: "value", typ: u(undefined, "any") },
    ], "any"),
    "HomeGatewayNeedsYou": o([
        { json: "asks", js: "asks", typ: u(undefined, a("")) },
        { json: "priority", js: "priority", typ: u(undefined, true) },
        { json: "settles", js: "settles", typ: u(undefined, true) },
        { json: "since", js: "since", typ: Date },
    ], "any"),
    "HomeGatewayNotebookEntry": o([
        { json: "changed_at", js: "changed_at", typ: u(undefined, Date) },
        { json: "is_folder", js: "is_folder", typ: true },
        { json: "path", js: "path", typ: "" },
        { json: "title", js: "title", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayNotebookFolder": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayNotebookFolderCmd") },
        { json: "folder", js: "folder", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayNotebookNotes": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayNotebookNotesCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "words", js: "words", typ: "" },
    ], "any"),
    "HomeGatewayNotebookResult": o([
        { json: "entries", js: "entries", typ: a(r("EntryElement")) },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayNotebookResultEvent") },
        { json: "more", js: "more", typ: true },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "EntryElement": o([
        { json: "changed_at", js: "changed_at", typ: u(undefined, Date) },
        { json: "is_folder", js: "is_folder", typ: true },
        { json: "path", js: "path", typ: "" },
        { json: "title", js: "title", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayPairingRevoke": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPairingRevokeCmd") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayPairingRevokeResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPairingRevokeResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayPing": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPingCmd") },
    ], "any"),
    "HomeGatewayPlan": o([
        { json: "note", js: "note", typ: u(undefined, "") },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayPlanGet": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPlanGetCmd") },
        { json: "plan", js: "plan", typ: r("Plan") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "Plan": o([
        { json: "note", js: "note", typ: u(undefined, "") },
        { json: "seed_id", js: "seed_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayPlanMark": o([
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayPlanMarkKind") },
        { json: "line", js: "line", typ: 0 },
        { json: "quote", js: "quote", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayPlanRead": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPlanReadEvent") },
        { json: "goes_to", js: "goes_to", typ: "" },
        { json: "no_receiver", js: "no_receiver", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "review", js: "review", typ: u(undefined, r("Review")) },
        { json: "text", js: "text", typ: "" },
        { json: "title", js: "title", typ: "" },
    ], "any"),
    "Review": o([
        { json: "marks", js: "marks", typ: a(r("MarkElement")) },
        { json: "sent_at", js: "sent_at", typ: Date },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "MarkElement": o([
        { json: "answer", js: "answer", typ: u(undefined, "") },
        { json: "mark", js: "mark", typ: r("Mark") },
        { json: "needs_user", js: "needs_user", typ: true },
    ], "any"),
    "Mark": o([
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: r("HomeGatewayPlanMarkKind") },
        { json: "line", js: "line", typ: 0 },
        { json: "quote", js: "quote", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayPlanReview": o([
        { json: "marks", js: "marks", typ: a(r("MarkElement")) },
        { json: "sent_at", js: "sent_at", typ: Date },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayPlanReviewChanged": o([
        { json: "event", js: "event", typ: r("HomeGatewayPlanReviewChangedEvent") },
        { json: "plan", js: "plan", typ: r("Plan") },
    ], "any"),
    "HomeGatewayPlanReviewSend": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPlanReviewSendCmd") },
        { json: "id", js: "id", typ: "" },
        { json: "marks", js: "marks", typ: a(r("Mark")) },
        { json: "plan", js: "plan", typ: r("Plan") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "settles", js: "settles", typ: a("") },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayPlanReviewSendResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPlanReviewSendResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "sent_to", js: "sent_to", typ: "" },
    ], "any"),
    "HomeGatewayPlotProgress": o([
        { json: "blocked", js: "blocked", typ: 0 },
        { json: "done", js: "done", typ: 0 },
        { json: "growing", js: "growing", typ: 0 },
        { json: "parked", js: "parked", typ: 0 },
        { json: "ready", js: "ready", typ: 0 },
        { json: "total", js: "total", typ: 0 },
        { json: "withered", js: "withered", typ: 0 },
    ], "any"),
    "HomeGatewayPointFiles": o([
        { json: "added", js: "added", typ: 0 },
        { json: "changes", js: "changes", typ: 0 },
        { json: "left_out", js: "left_out", typ: 0 },
        { json: "removed", js: "removed", typ: 0 },
    ], "any"),
    "HomeGatewayPong": o([
        { json: "event", js: "event", typ: r("HomeGatewayPongEvent") },
    ], "any"),
    "HomeGatewayProfile": o([
        { json: "id", js: "id", typ: "" },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "HomeGatewayPushBell": o([
        { json: "level", js: "level", typ: r("HomeGatewayPushLevel") },
        { json: "scope", js: "scope", typ: r("HomeGatewayPushBellScope") },
        { json: "until", js: "until", typ: u(undefined, Date) },
    ], "any"),
    "HomeGatewayPushBellClear": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPushBellClearCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "scope", js: "scope", typ: r("HomeGatewayPushBellScope") },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayPushBellClearResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPushBellClearResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayPushBellSet": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPushBellSetCmd") },
        { json: "level", js: "level", typ: r("HomeGatewayPushLevel") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "scope", js: "scope", typ: r("HomeGatewayPushBellScope") },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "until", js: "until", typ: u(undefined, Date) },
    ], "any"),
    "HomeGatewayPushBellSetResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPushBellSetResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayPushKey": o([
        { json: "id", js: "id", typ: "" },
        { json: "key", js: "key", typ: "" },
    ], "any"),
    "HomeGatewayPushPrefs": o([
        { json: "default_level", js: "default_level", typ: r("HomeGatewayPushLevel") },
        { json: "paused", js: "paused", typ: u(undefined, true) },
        { json: "paused_until", js: "paused_until", typ: u(undefined, Date) },
        { json: "rules", js: "rules", typ: u(undefined, r("Rules")) },
    ], "any"),
    "Rules": o([
        { json: "asks_always", js: "asks_always", typ: true },
        { json: "notify", js: "notify", typ: r("HomeGatewayPushNotify") },
        { json: "roles", js: "roles", typ: a("") },
    ], "any"),
    "HomeGatewayPushPrefsEvent": o([
        { json: "event", js: "event", typ: r("HomeGatewayPushPrefsEventEvent") },
        { json: "push_prefs", js: "push_prefs", typ: r("PushPrefs") },
    ], "any"),
    "PushPrefs": o([
        { json: "default_level", js: "default_level", typ: r("HomeGatewayPushLevel") },
        { json: "paused", js: "paused", typ: u(undefined, true) },
        { json: "paused_until", js: "paused_until", typ: u(undefined, Date) },
        { json: "rules", js: "rules", typ: u(undefined, r("Rules")) },
    ], "any"),
    "HomeGatewayPushPrefsSet": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayPushPrefsSetCmd") },
        { json: "default_level", js: "default_level", typ: u(undefined, r("HomeGatewayPushLevel")) },
        { json: "paused", js: "paused", typ: u(undefined, true) },
        { json: "paused_until", js: "paused_until", typ: u(undefined, Date) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "rules", js: "rules", typ: u(undefined, r("Rules")) },
    ], "any"),
    "HomeGatewayPushPrefsSetResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayPushPrefsSetResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayPushRules": o([
        { json: "asks_always", js: "asks_always", typ: true },
        { json: "notify", js: "notify", typ: r("HomeGatewayPushNotify") },
        { json: "roles", js: "roles", typ: a("") },
    ], "any"),
    "HomeGatewayQueueFoldSet": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayQueueFoldSetCmd") },
        { json: "fold", js: "fold", typ: true },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayQueueFoldSetResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayQueueFoldSetResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayQueueOrder": o([
        { json: "places", js: "places", typ: a(r("PlaceElement")) },
        { json: "revision", js: "revision", typ: 0 },
    ], "any"),
    "PlaceElement": o([
        { json: "ask_id", js: "ask_id", typ: u(undefined, "") },
        { json: "next", js: "next", typ: u(undefined, 0) },
        { json: "session_id", js: "session_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayQueuePlace": o([
        { json: "ask_id", js: "ask_id", typ: u(undefined, "") },
        { json: "next", js: "next", typ: u(undefined, 0) },
        { json: "session_id", js: "session_id", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayRefused": o([
        { json: "event", js: "event", typ: r("HomeGatewayRefusedEvent") },
        { json: "message", js: "message", typ: "" },
    ], "any"),
    "HomeGatewayResolvedRef": o([
        { json: "ref", js: "ref", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewayResolvedSlug": o([
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "slug", js: "slug", typ: "" },
    ], "any"),
    "HomeGatewaySeed": o([
        { json: "checks", js: "checks", typ: u(undefined, r("Checks")) },
        { json: "claimed", js: "claimed", typ: true },
        { json: "id", js: "id", typ: "" },
        { json: "plot_id", js: "plot_id", typ: u(undefined, "") },
        { json: "progress", js: "progress", typ: u(undefined, r("Progress")) },
        { json: "ready", js: "ready", typ: true },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "slug", js: "slug", typ: "" },
        { json: "state_changed_at", js: "state_changed_at", typ: Date },
        { json: "status", js: "status", typ: r("HomeGatewaySeedStatus") },
        { json: "tender", js: "tender", typ: u(undefined, "") },
        { json: "title", js: "title", typ: "" },
        { json: "wait", js: "wait", typ: u(undefined, r("Wait")) },
        { json: "waits_for", js: "waits_for", typ: a("") },
    ], "any"),
    "HomeGatewaySeedBlockToggle": o([
        { json: "block_id", js: "block_id", typ: "" },
        { json: "body_doc_sha256", js: "body_doc_sha256", typ: "" },
        { json: "checked", js: "checked", typ: true },
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedBlockToggleCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedBodyChunk": o([
        { json: "body_sha256", js: "body_sha256", typ: "" },
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewaySeedBodyChunkEvent") },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "size", js: "size", typ: 0 },
    ], "any"),
    "HomeGatewaySeedBodyGet": o([
        { json: "body_sha256", js: "body_sha256", typ: u(undefined, "") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedBodyGetCmd") },
        { json: "format", js: "format", typ: u(undefined, r("HomeGatewaySeedBodyFormat")) },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedBodyMismatch": o([
        { json: "body_sha256", js: "body_sha256", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewaySeedBodyMismatchEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "size", js: "size", typ: 0 },
    ], "any"),
    "HomeGatewaySeedChanged": o([
        { json: "event", js: "event", typ: r("HomeGatewaySeedChangedEvent") },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedCheck": o([
        { json: "from", js: "from", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "state", js: "state", typ: r("HomeGatewayCheckState") },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewaySeedDetail": o([
        { json: "body", js: "body", typ: "" },
        { json: "body_doc_json", js: "body_doc_json", typ: u(undefined, "") },
        { json: "body_doc_sha256", js: "body_doc_sha256", typ: u(undefined, "") },
        { json: "body_doc_too_large_bytes", js: "body_doc_too_large_bytes", typ: u(undefined, 0) },
        { json: "body_sha256", js: "body_sha256", typ: u(undefined, "") },
        { json: "body_too_large_bytes", js: "body_too_large_bytes", typ: u(undefined, 0) },
        { json: "checks", js: "checks", typ: a(r("CheckElement")) },
        { json: "children", js: "children", typ: a(r("Seed")) },
        { json: "event", js: "event", typ: r("HomeGatewaySeedDetailEvent") },
        { json: "log", js: "log", typ: a(r("LogElement")) },
        { json: "log_total", js: "log_total", typ: 0 },
        { json: "max_frame_bytes", js: "max_frame_bytes", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed", js: "seed", typ: r("Seed") },
    ], "any"),
    "CheckElement": o([
        { json: "from", js: "from", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "state", js: "state", typ: r("HomeGatewayCheckState") },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "LogElement": o([
        { json: "author", js: "author", typ: "" },
        { json: "body", js: "body", typ: "" },
        { json: "created_at", js: "created_at", typ: Date },
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: "" },
    ], "any"),
    "HomeGatewaySeedError": o([
        { json: "event", js: "event", typ: r("HomeGatewaySeedErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedGet": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedGetCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedLogEntry": o([
        { json: "author", js: "author", typ: "" },
        { json: "body", js: "body", typ: "" },
        { json: "created_at", js: "created_at", typ: Date },
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: "" },
    ], "any"),
    "HomeGatewaySeedLookup": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedLookupCmd") },
        { json: "ids", js: "ids", typ: a("") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "slugs", js: "slugs", typ: u(undefined, a("")) },
    ], "any"),
    "HomeGatewaySeedLookupResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySeedLookupResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "resolved_slugs", js: "resolved_slugs", typ: u(undefined, a(r("ResolvedSlugElement"))) },
        { json: "seeds", js: "seeds", typ: a(r("Seed")) },
    ], "any"),
    "ResolvedSlugElement": o([
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "slug", js: "slug", typ: "" },
    ], "any"),
    "HomeGatewaySeedMention": o([
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewaySeedMove": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedMoveCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
        { json: "text", js: "text", typ: "" },
        { json: "verb", js: "verb", typ: r("HomeGatewaySeedVerb") },
    ], "any"),
    "HomeGatewaySeedNoteCommand": o([
        { json: "body", js: "body", typ: "" },
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedNoteCommandCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedResult": o([
        { json: "body_doc_sha256", js: "body_doc_sha256", typ: u(undefined, "") },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySeedResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySeedWait": o([
        { json: "check", js: "check", typ: u(undefined, r("Check")) },
        { json: "conditions", js: "conditions", typ: a(r("ConditionElement")) },
        { json: "deadline", js: "deadline", typ: Date },
        { json: "ended", js: "ended", typ: u(undefined, r("Ended")) },
        { json: "note", js: "note", typ: "" },
        { json: "resume_blocked", js: "resume_blocked", typ: u(undefined, "") },
        { json: "tender_session", js: "tender_session", typ: u(undefined, "") },
        { json: "wakes", js: "wakes", typ: r("HomeGatewayWaitWakes") },
    ], "any"),
    "HomeGatewaySeedWaitEndCommand": o([
        { json: "action", js: "action", typ: r("HomeGatewaySeedWaitAction") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySeedWaitEndCommandCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "seed_id", js: "seed_id", typ: "" },
    ], "any"),
    "HomeGatewaySentPlanMark": o([
        { json: "answer", js: "answer", typ: u(undefined, "") },
        { json: "mark", js: "mark", typ: r("Mark") },
        { json: "needs_user", js: "needs_user", typ: true },
    ], "any"),
    "HomeGatewaySession": o([
        { json: "agent", js: "agent", typ: "" },
        { json: "agent_logo", js: "agent_logo", typ: u(undefined, "") },
        { json: "agent_name", js: "agent_name", typ: u(undefined, "") },
        { json: "bot", js: "bot", typ: u(undefined, "") },
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "closed_dispatchers", js: "closed_dispatchers", typ: u(undefined, a(r("ClosedDispatcherElement"))) },
        { json: "crew_member", js: "crew_member", typ: u(undefined, "") },
        { json: "crew_member_icon", js: "crew_member_icon", typ: u(undefined, "") },
        { json: "crew_member_icon_png", js: "crew_member_icon_png", typ: u(undefined, "") },
        { json: "crew_member_name", js: "crew_member_name", typ: u(undefined, "") },
        { json: "delegation_role", js: "delegation_role", typ: u(undefined, r("DelegationRole")) },
        { json: "description", js: "description", typ: u(undefined, "") },
        { json: "dispatcher_session_id", js: "dispatcher_session_id", typ: u(undefined, "") },
        { json: "failure", js: "failure", typ: u(undefined, r("HomeGatewayChatFailureKind")) },
        { json: "host", js: "host", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: u(undefined, r("HomeGatewaySessionKind")) },
        { json: "last_line", js: "last_line", typ: u(undefined, "") },
        { json: "last_line_at", js: "last_line_at", typ: u(undefined, Date) },
        { json: "launch", js: "launch", typ: u(undefined, r("Launch")) },
        { json: "needs_you", js: "needs_you", typ: u(undefined, r("NeedsYou")) },
        { json: "offline", js: "offline", typ: true },
        { json: "pick_failure", js: "pick_failure", typ: u(undefined, r("HomeGatewayChatFailureKind")) },
        { json: "push_bell", js: "push_bell", typ: u(undefined, r("PushBell")) },
        { json: "running", js: "running", typ: u(undefined, 0) },
        { json: "scroll_to_bottom", js: "scroll_to_bottom", typ: u(undefined, "") },
        { json: "state", js: "state", typ: r("HomeGatewaySessionState") },
        { json: "terminal_id", js: "terminal_id", typ: u(undefined, "") },
        { json: "title", js: "title", typ: "" },
        { json: "turn_owed", js: "turn_owed", typ: u(undefined, true) },
        { json: "unread", js: "unread", typ: u(undefined, 0) },
        { json: "waiting_since", js: "waiting_since", typ: u(undefined, Date) },
        { json: "worker_of", js: "worker_of", typ: u(undefined, "") },
    ], "any"),
    "ClosedDispatcherElement": o([
        { json: "agent", js: "agent", typ: "" },
        { json: "delegation_role", js: "delegation_role", typ: u(undefined, r("DelegationRole")) },
        { json: "dispatcher_session_id", js: "dispatcher_session_id", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "title", js: "title", typ: "" },
    ], "any"),
    "Launch": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "step", js: "step", typ: "" },
    ], "any"),
    "NeedsYou": o([
        { json: "asks", js: "asks", typ: u(undefined, a("")) },
        { json: "priority", js: "priority", typ: u(undefined, true) },
        { json: "settles", js: "settles", typ: u(undefined, true) },
        { json: "since", js: "since", typ: Date },
    ], "any"),
    "PushBell": o([
        { json: "level", js: "level", typ: r("HomeGatewayPushLevel") },
        { json: "scope", js: "scope", typ: r("HomeGatewayPushBellScope") },
        { json: "until", js: "until", typ: u(undefined, Date) },
    ], "any"),
    "HomeGatewaySessionClose": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySessionCloseCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionCloseResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySessionCloseResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionFile": o([
        { json: "at", js: "at", typ: Date },
        { json: "how", js: "how", typ: r("HomeGatewaySessionFileUse") },
        { json: "path", js: "path", typ: "" },
    ], "any"),
    "HomeGatewaySessionFiles": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySessionFilesCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionFilesResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySessionFilesResultEvent") },
        { json: "files", js: "files", typ: a(r("FileElement")) },
        { json: "folder", js: "folder", typ: "" },
        { json: "more", js: "more", typ: true },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "FileElement": o([
        { json: "at", js: "at", typ: Date },
        { json: "how", js: "how", typ: r("HomeGatewaySessionFileUse") },
        { json: "path", js: "path", typ: "" },
    ], "any"),
    "HomeGatewaySessionReopen": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySessionReopenCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionReopenResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySessionReopenResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionSettle": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySessionSettleCmd") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionSettleResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySessionSettleResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySessions": o([
        { json: "board", js: "board", typ: u(undefined, true) },
        { json: "crew_between_sessions", js: "crew_between_sessions", typ: u(undefined, a(r("CrewBetweenSessionElement"))) },
        { json: "event", js: "event", typ: r("HomeGatewaySessionsEvent") },
        { json: "for_bots", js: "for_bots", typ: u(undefined, a(r("ForBotElement"))) },
        { json: "queue_fold", js: "queue_fold", typ: u(undefined, true) },
        { json: "queue_holds_asks", js: "queue_holds_asks", typ: u(undefined, true) },
        { json: "queue_order", js: "queue_order", typ: u(undefined, r("QueueOrder")) },
        { json: "sessions", js: "sessions", typ: a(r("ForBotElement")) },
    ], "any"),
    "CrewBetweenSessionElement": o([
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "crew_member", js: "crew_member", typ: "" },
        { json: "crew_member_icon", js: "crew_member_icon", typ: u(undefined, "") },
        { json: "crew_member_icon_png", js: "crew_member_icon_png", typ: u(undefined, "") },
        { json: "crew_member_name", js: "crew_member_name", typ: "" },
    ], "any"),
    "ForBotElement": o([
        { json: "agent", js: "agent", typ: "" },
        { json: "agent_logo", js: "agent_logo", typ: u(undefined, "") },
        { json: "agent_name", js: "agent_name", typ: u(undefined, "") },
        { json: "bot", js: "bot", typ: u(undefined, "") },
        { json: "chief", js: "chief", typ: u(undefined, true) },
        { json: "closed_dispatchers", js: "closed_dispatchers", typ: u(undefined, a(r("ClosedDispatcherElement"))) },
        { json: "crew_member", js: "crew_member", typ: u(undefined, "") },
        { json: "crew_member_icon", js: "crew_member_icon", typ: u(undefined, "") },
        { json: "crew_member_icon_png", js: "crew_member_icon_png", typ: u(undefined, "") },
        { json: "crew_member_name", js: "crew_member_name", typ: u(undefined, "") },
        { json: "delegation_role", js: "delegation_role", typ: u(undefined, r("DelegationRole")) },
        { json: "description", js: "description", typ: u(undefined, "") },
        { json: "dispatcher_session_id", js: "dispatcher_session_id", typ: u(undefined, "") },
        { json: "failure", js: "failure", typ: u(undefined, r("HomeGatewayChatFailureKind")) },
        { json: "host", js: "host", typ: u(undefined, "") },
        { json: "id", js: "id", typ: "" },
        { json: "kind", js: "kind", typ: u(undefined, r("HomeGatewaySessionKind")) },
        { json: "last_line", js: "last_line", typ: u(undefined, "") },
        { json: "last_line_at", js: "last_line_at", typ: u(undefined, Date) },
        { json: "launch", js: "launch", typ: u(undefined, r("Launch")) },
        { json: "needs_you", js: "needs_you", typ: u(undefined, r("NeedsYou")) },
        { json: "offline", js: "offline", typ: true },
        { json: "pick_failure", js: "pick_failure", typ: u(undefined, r("HomeGatewayChatFailureKind")) },
        { json: "push_bell", js: "push_bell", typ: u(undefined, r("PushBell")) },
        { json: "running", js: "running", typ: u(undefined, 0) },
        { json: "scroll_to_bottom", js: "scroll_to_bottom", typ: u(undefined, "") },
        { json: "state", js: "state", typ: r("HomeGatewaySessionState") },
        { json: "terminal_id", js: "terminal_id", typ: u(undefined, "") },
        { json: "title", js: "title", typ: "" },
        { json: "turn_owed", js: "turn_owed", typ: u(undefined, true) },
        { json: "unread", js: "unread", typ: u(undefined, 0) },
        { json: "waiting_since", js: "waiting_since", typ: u(undefined, Date) },
        { json: "worker_of", js: "worker_of", typ: u(undefined, "") },
    ], "any"),
    "QueueOrder": o([
        { json: "places", js: "places", typ: a(r("PlaceElement")) },
        { json: "revision", js: "revision", typ: 0 },
    ], "any"),
    "HomeGatewaySessionsClosed": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySessionsClosedCmd") },
        { json: "ids", js: "ids", typ: a("") },
        { json: "refs", js: "refs", typ: u(undefined, a("")) },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySessionsClosedResult": o([
        { json: "closed", js: "closed", typ: a("") },
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySessionsClosedResultEvent") },
        { json: "logos", js: "logos", typ: u(undefined, a(r("LogoElement"))) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "resolved", js: "resolved", typ: u(undefined, a(r("ResolvedElement"))) },
        { json: "workers", js: "workers", typ: u(undefined, a(r("WorkerElement"))) },
    ], "any"),
    "LogoElement": o([
        { json: "agent_logo", js: "agent_logo", typ: "" },
        { json: "id", js: "id", typ: "" },
    ], "any"),
    "ResolvedElement": o([
        { json: "ref", js: "ref", typ: "" },
        { json: "session_id", js: "session_id", typ: "" },
    ], "any"),
    "WorkerElement": o([
        { json: "id", js: "id", typ: "" },
        { json: "worker_seed", js: "worker_seed", typ: "" },
    ], "any"),
    "HomeGatewayShareDiscard": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayShareDiscardCmd") },
        { json: "file_ids", js: "file_ids", typ: a("") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayShareDiscardResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayShareDiscardResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayShareFile": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayShareFileCmd") },
        { json: "data_base64", js: "data_base64", typ: "" },
        { json: "file_id", js: "file_id", typ: "" },
        { json: "is_last", js: "is_last", typ: true },
        { json: "name", js: "name", typ: "" },
        { json: "offset", js: "offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "share_id", js: "share_id", typ: "" },
    ], "any"),
    "HomeGatewayShareFileResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayShareFileResultEvent") },
        { json: "next_offset", js: "next_offset", typ: 0 },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayShareSend": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewayShareSendCmd") },
        { json: "crew_member", js: "crew_member", typ: u(undefined, "") },
        { json: "file_ids", js: "file_ids", typ: a("") },
        { json: "module", js: "module", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "session_id", js: "session_id", typ: u(undefined, "") },
        { json: "share_id", js: "share_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "HomeGatewayShareSendResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewayShareSendResultEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySurfaceAction": o([
        { json: "action", js: "action", typ: "" },
        { json: "args", js: "args", typ: m("any") },
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySurfaceActionCmd") },
        { json: "node_id", js: "node_id", typ: "" },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "run_id", js: "run_id", typ: "" },
        { json: "surface", js: "surface", typ: "" },
    ], "any"),
    "HomeGatewaySurfaceActionResult": o([
        { json: "error", js: "error", typ: u(undefined, "") },
        { json: "event", js: "event", typ: r("HomeGatewaySurfaceActionResultEvent") },
        { json: "outcome", js: "outcome", typ: u(undefined, r("HomeGatewayActionOutcome")) },
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewaySurfaceChanged": o([
        { json: "closed", js: "closed", typ: u(undefined, true) },
        { json: "event", js: "event", typ: r("HomeGatewaySurfaceChangedEvent") },
        { json: "nodes", js: "nodes", typ: u(undefined, m("any")) },
        { json: "off", js: "off", typ: u(undefined, true) },
        { json: "surface", js: "surface", typ: "" },
        { json: "title", js: "title", typ: u(undefined, "") },
        { json: "too_large_bytes", js: "too_large_bytes", typ: u(undefined, 0) },
    ], "any"),
    "HomeGatewaySurfaceClose": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySurfaceCloseCmd") },
        { json: "surface", js: "surface", typ: "" },
    ], "any"),
    "HomeGatewaySurfaceOpen": o([
        { json: "cmd", js: "cmd", typ: r("HomeGatewaySurfaceOpenCmd") },
        { json: "surface", js: "surface", typ: "" },
    ], "any"),
    "HomeGatewayUnserved": o([
        { json: "cmd", js: "cmd", typ: "" },
        { json: "event", js: "event", typ: r("HomeGatewayUnservedEvent") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "HomeGatewayWaitCondition": o([
        { json: "kind", js: "kind", typ: r("HomeGatewayWaitConditionKind") },
        { json: "target", js: "target", typ: "" },
    ], "any"),
    "HomeGatewayWaitEnd": o([
        { json: "at", js: "at", typ: Date },
        { json: "cause", js: "cause", typ: r("HomeGatewayWaitEndCause") },
        { json: "detail", js: "detail", typ: u(undefined, "") },
        { json: "woke", js: "woke", typ: u(undefined, "") },
    ], "any"),
    "HomeGatewayWakeCheck": o([
        { json: "reason", js: "reason", typ: u(undefined, "") },
        { json: "state", js: "state", typ: r("HomeGatewayWakeCheckState") },
    ], "any"),
    "HomeGatewayWelcome": o([
        { json: "api", js: "api", typ: 0 },
        { json: "event", js: "event", typ: r("HomeGatewayWelcomeEvent") },
        { json: "home_name", js: "home_name", typ: "" },
        { json: "profile", js: "profile", typ: r("Profile") },
        { json: "push_key", js: "push_key", typ: u(undefined, r("PushKey")) },
        { json: "push_prefs", js: "push_prefs", typ: u(undefined, r("PushPrefs")) },
    ], "any"),
    "Profile": o([
        { json: "id", js: "id", typ: "" },
        { json: "name", js: "name", typ: "" },
    ], "any"),
    "PushKey": o([
        { json: "id", js: "id", typ: "" },
        { json: "key", js: "key", typ: "" },
    ], "any"),
    "SubmitPrompt": o([
        { json: "after_turn", js: "after_turn", typ: u(undefined, true) },
        { json: "back_to", js: "back_to", typ: u(undefined, 0) },
        { json: "cmd", js: "cmd", typ: r("SubmitPromptCmd") },
        { json: "note", js: "note", typ: u(undefined, "") },
        { json: "pictures", js: "pictures", typ: u(undefined, a("")) },
        { json: "place", js: "place", typ: u(undefined, 0) },
        { json: "request_id", js: "request_id", typ: "" },
        { json: "restore_files", js: "restore_files", typ: u(undefined, true) },
        { json: "session_id", js: "session_id", typ: "" },
        { json: "text", js: "text", typ: "" },
    ], "any"),
    "SubmitResult": o([
        { json: "delivered", js: "delivered", typ: true },
        { json: "event", js: "event", typ: r("SubmitResultEvent") },
        { json: "failure", js: "failure", typ: u(undefined, r("Failure")) },
        { json: "message", js: "message", typ: u(undefined, "") },
        { json: "request_id", js: "request_id", typ: "" },
    ], "any"),
    "TerminalAttach": o([
        { json: "cmd", js: "cmd", typ: r("TerminalAttachCmd") },
        { json: "cols", js: "cols", typ: 0 },
        { json: "credit", js: "credit", typ: 0 },
        { json: "rows", js: "rows", typ: 0 },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalCredit": o([
        { json: "bytes", js: "bytes", typ: 0 },
        { json: "cmd", js: "cmd", typ: r("TerminalCreditCmd") },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalDetach": o([
        { json: "cmd", js: "cmd", typ: r("TerminalDetachCmd") },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalEnded": o([
        { json: "event", js: "event", typ: r("TerminalEndedEvent") },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalError": o([
        { json: "event", js: "event", typ: r("TerminalErrorEvent") },
        { json: "message", js: "message", typ: "" },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalFocus": o([
        { json: "cmd", js: "cmd", typ: r("TerminalFocusCmd") },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalInput": o([
        { json: "cmd", js: "cmd", typ: r("TerminalInputCmd") },
        { json: "data", js: "data", typ: "" },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalResize": o([
        { json: "cmd", js: "cmd", typ: r("TerminalResizeCmd") },
        { json: "cols", js: "cols", typ: 0 },
        { json: "rows", js: "rows", typ: 0 },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalResized": o([
        { json: "cols", js: "cols", typ: 0 },
        { json: "event", js: "event", typ: r("TerminalResizedEvent") },
        { json: "rows", js: "rows", typ: 0 },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "TerminalScreen": o([
        { json: "ansi", js: "ansi", typ: "" },
        { json: "cols", js: "cols", typ: 0 },
        { json: "event", js: "event", typ: r("TerminalScreenEvent") },
        { json: "rows", js: "rows", typ: 0 },
        { json: "seq", js: "seq", typ: 0 },
        { json: "terminal_id", js: "terminal_id", typ: "" },
    ], "any"),
    "HomeGatewayApprovalRuleScope": [
        "always",
        "session",
        "unknown",
    ],
    "HomeGatewayApprovalRuleRevokeCmd": [
        "approval_rule_revoke",
    ],
    "HomeGatewayApprovalRulesCmd": [
        "approval_rules",
    ],
    "HomeGatewayArtifactChangedEvent": [
        "artifact_changed",
    ],
    "HomeGatewayArtifactChunkEvent": [
        "artifact_chunk",
    ],
    "HomeGatewayArtifactCloseCmd": [
        "artifact_close",
    ],
    "HomeGatewayArtifactCommentCommandCmd": [
        "artifact_comment",
    ],
    "HomeGatewayArtifactCommentResultEvent": [
        "artifact_comment_result",
    ],
    "HomeGatewayArtifactErrorEvent": [
        "artifact_error",
    ],
    "HomeGatewayArtifactGetCmd": [
        "artifact_get",
    ],
    "HomeGatewayArtifactOpenCmd": [
        "artifact_open",
    ],
    "HomeGatewayAskCommandRunState": [
        "ended",
        "not_ended",
        "refused",
        "running",
        "unknown",
    ],
    "HomeGatewayAskQuestionKind": [
        "any",
        "file",
        "number",
        "one",
        "text",
        "unknown",
    ],
    "HomeGatewayAskWhenOp": [
        "eq",
        "neq",
        "unknown",
    ],
    "HomeGatewayAskAnswerCommandCmd": [
        "ask_answer",
    ],
    "HomeGatewayAskAnswerResultEvent": [
        "ask_answer_result",
    ],
    "HomeGatewayAskCommandOpenCmd": [
        "ask_command_open",
    ],
    "HomeGatewayAskCommandOpenResultEvent": [
        "ask_command_open_result",
    ],
    "HomeGatewayAskDismissCommandCmd": [
        "ask_dismiss",
    ],
    "HomeGatewayAskDismissResultEvent": [
        "ask_dismiss_result",
    ],
    "HomeGatewayAskEventEvent": [
        "ask",
    ],
    "HomeGatewayAskImageCmd": [
        "ask_image",
    ],
    "HomeGatewayAskImageChunkEvent": [
        "ask_image_chunk",
    ],
    "HomeGatewayAskImageErrorEvent": [
        "ask_image_error",
    ],
    "HomeGatewayAskSeedMentionsCmd": [
        "ask_seed_mentions",
    ],
    "HomeGatewayAskSeedMentionsResultEvent": [
        "ask_seed_mentions_result",
    ],
    "HomeGatewayAsksEvent": [
        "asks",
    ],
    "HomeGatewayAttachmentDiscardCmd": [
        "attachment_discard",
    ],
    "HomeGatewayAttachmentDiscardResultEvent": [
        "attachment_discard_result",
    ],
    "HomeGatewayAttachmentOwnerKind": [
        "ask",
        "chat",
    ],
    "HomeGatewayAttachmentPutCmd": [
        "attachment_put",
    ],
    "HomeGatewayAttachmentPutResultEvent": [
        "attachment_put_result",
    ],
    "HomeGatewayAttnDataEvent": [
        "attn_data",
    ],
    "HomeGatewayModuleDataIn": [
        "machine",
        "window",
    ],
    "HomeGatewayCardUnwatchCmd": [
        "card_unwatch",
    ],
    "HomeGatewayCardWatchCmd": [
        "card_watch",
    ],
    "HomeGatewayChatApprovalChoice": [
        "always",
        "now",
        "refuse",
        "session",
    ],
    "HomeGatewayChatApproveCmd": [
        "chat_approve",
    ],
    "HomeGatewayChatApproveResultEvent": [
        "chat_approve_result",
    ],
    "HomeGatewayChatBackgroundCmd": [
        "chat_background",
    ],
    "HomeGatewayChatBringBackCmd": [
        "chat_bring_back",
    ],
    "HomeGatewayChatCallStopCmd": [
        "chat_call_stop",
    ],
    "HomeGatewayChatContinueCmd": [
        "chat_continue",
    ],
    "HomeGatewayChatDismissFailureCmd": [
        "chat_dismiss_failure",
    ],
    "HomeGatewayChatDismissTarget": [
        "pick",
        "run",
    ],
    "HomeGatewayChatDraftChangedEvent": [
        "chat_draft",
    ],
    "HomeGatewayChatDraftSaveCmd": [
        "chat_draft_save",
    ],
    "HomeGatewayChatDraftSaveResultEvent": [
        "chat_draft_save_result",
    ],
    "HomeGatewayChatDraftsEvent": [
        "chat_drafts",
    ],
    "HomeGatewayChatFailureKind": [
        "agent_exited",
        "agent_silent",
        "attn_failed",
        "context_full",
        "key_refused",
        "mode_failed",
        "model_not_offered",
        "no_credit",
        "not_started",
        "overloaded",
        "rate_limited",
        "signed_out",
        "storage_failed",
        "switch_failed",
        "unknown",
    ],
    "HomeGatewayChatFailureStep": [
        "choose_model",
        "compact",
        "connect",
        "details",
        "install",
        "restart",
        "retry",
        "sign_in",
        "switch_model",
        "unknown",
        "wait",
    ],
    "HomeGatewayChatFileBringCmd": [
        "chat_file_bring",
    ],
    "HomeGatewayChatFileBringResultEvent": [
        "chat_file_bring_result",
    ],
    "HomeGatewayChatFileDiffCmd": [
        "chat_file_diff",
    ],
    "HomeGatewayChatModelCmd": [
        "chat_model",
    ],
    "HomeGatewayChatModelsCmd": [
        "chat_models",
    ],
    "HomeGatewayChatModelsResultEvent": [
        "chat_models_result",
    ],
    "HomeGatewayChatAgentStatus": [
        "ready",
        "signed_out",
        "unavailable",
        "unknown",
    ],
    "HomeGatewayChatNoteCmd": [
        "chat_note",
    ],
    "HomeGatewayChatPictureCmd": [
        "chat_picture",
    ],
    "HomeGatewayChatPictureChunkEvent": [
        "chat_picture_chunk",
    ],
    "HomeGatewayChatPictureErrorEvent": [
        "chat_picture_error",
    ],
    "HomeGatewayChatPointFilesCmd": [
        "chat_point_files",
    ],
    "HomeGatewayChatResultEvent": [
        "chat_result",
    ],
    "HomeGatewayChatRowsCmd": [
        "chat_rows",
    ],
    "HomeGatewayChatRowsResultEvent": [
        "chat_rows_result",
    ],
    "HomeGatewayChatStopCmd": [
        "chat_stop",
    ],
    "HomeGatewayChatTreeCmd": [
        "chat_tree",
    ],
    "HomeGatewayChatWatchCmd": [
        "chat_watch",
    ],
    "HomeGatewayCourierACKCmd": [
        "courier_ack",
    ],
    "HomeGatewayCourierCloseCmd": [
        "courier_close",
    ],
    "HomeGatewayCourierEndedEvent": [
        "courier_ended",
    ],
    "HomeGatewayCrewStartCmd": [
        "crew_start",
    ],
    "HomeGatewayCrewStartResultEvent": [
        "crew_start_result",
    ],
    "HomeGatewayFileChunkCmd": [
        "file_chunk",
    ],
    "HomeGatewayFileCloseCmd": [
        "file_close",
    ],
    "HomeGatewayFileCommentCommandCmd": [
        "file_comment",
    ],
    "HomeGatewayFileCommentResultEvent": [
        "file_comment_result",
    ],
    "HomeGatewayFileCommentsCmd": [
        "file_comments",
    ],
    "HomeGatewayFileCommentsResultEvent": [
        "file_comments_result",
    ],
    "HomeGatewayFileErrorEvent": [
        "file_error",
    ],
    "HomeGatewayFileOpenCmd": [
        "file_open",
    ],
    "HomeGatewayFileOpenedEvent": [
        "file_opened",
    ],
    "HomeGatewayFileKind": [
        "markdown",
        "other",
        "pdf",
        "picture",
        "text",
        "unknown",
        "video",
    ],
    "HomeGatewaySeedStatus": [
        "growing",
        "harvested",
        "parked",
        "planted",
        "unknown",
        "withered",
    ],
    "HomeGatewayGardenEvent": [
        "garden",
    ],
    "HomeGatewayGardenSearchCmd": [
        "garden_search",
    ],
    "HomeGatewayGardenSearchResultEvent": [
        "garden_search_result",
    ],
    "HomeGatewayGardenSeedsEvent": [
        "garden_seeds",
    ],
    "HomeGatewayWakeCheckState": [
        "at_risk",
        "ok",
        "unknown",
    ],
    "HomeGatewayWaitConditionKind": [
        "pull_request",
        "seed_closes",
        "unknown",
    ],
    "HomeGatewayWaitEndCause": [
        "answer",
        "canceled",
        "condition",
        "deadline",
        "message",
        "new_tender",
        "news",
        "seed_closed",
        "unknown",
        "wake_now",
    ],
    "HomeGatewayWaitWakes": [
        "closed_session",
        "member",
        "open_session",
        "unknown",
    ],
    "HomeGatewayHarnessLogoCmd": [
        "harness_logo",
    ],
    "HomeGatewayHarnessLogoResultEvent": [
        "harness_logo_result",
    ],
    "HomeGatewayHelloCmd": [
        "hello",
    ],
    "HomeGatewayModuleChangedEvent": [
        "module_changed",
    ],
    "HomeGatewayModuleResultEvent": [
        "module_result",
    ],
    "HomeGatewayActionOutcome": [
        "ok",
        "refused",
        "unknown",
    ],
    "HomeGatewayModuleRunCmd": [
        "module_run",
    ],
    "HomeGatewayModuleSourcesEvent": [
        "module_sources",
    ],
    "HomeGatewayModuleWriteCmd": [
        "module_write",
    ],
    "HomeGatewayNotebookFolderCmd": [
        "notebook_folder",
    ],
    "HomeGatewayNotebookNotesCmd": [
        "notebook_notes",
    ],
    "HomeGatewayNotebookResultEvent": [
        "notebook_result",
    ],
    "HomeGatewayPairingRevokeCmd": [
        "pairing_revoke",
    ],
    "HomeGatewayPairingRevokeResultEvent": [
        "pairing_revoke_result",
    ],
    "HomeGatewayPingCmd": [
        "ping",
    ],
    "HomeGatewayPlanGetCmd": [
        "plan_get",
    ],
    "HomeGatewayPlanMarkKind": [
        "change",
        "question",
        "remove",
        "unknown",
    ],
    "HomeGatewayPlanReadEvent": [
        "plan_read",
    ],
    "HomeGatewayPlanReviewChangedEvent": [
        "plan_review_changed",
    ],
    "HomeGatewayPlanReviewSendCmd": [
        "plan_review_send",
    ],
    "HomeGatewayPlanReviewSendResultEvent": [
        "plan_review_send_result",
    ],
    "HomeGatewayPongEvent": [
        "pong",
    ],
    "HomeGatewayPushLevel": [
        "all",
        "attention",
        "none",
        "unknown",
    ],
    "HomeGatewayPushBellScope": [
        "phone",
        "session",
        "unknown",
    ],
    "HomeGatewayPushBellClearCmd": [
        "push_bell_clear",
    ],
    "HomeGatewayPushBellClearResultEvent": [
        "push_bell_clear_result",
    ],
    "HomeGatewayPushBellSetCmd": [
        "push_bell_set",
    ],
    "HomeGatewayPushBellSetResultEvent": [
        "push_bell_set_result",
    ],
    "HomeGatewayPushNotify": [
        "all",
        "none",
        "roles",
        "unknown",
    ],
    "HomeGatewayPushPrefsEventEvent": [
        "push_prefs",
    ],
    "HomeGatewayPushPrefsSetCmd": [
        "push_prefs_set",
    ],
    "HomeGatewayPushPrefsSetResultEvent": [
        "push_prefs_set_result",
    ],
    "HomeGatewayQueueFoldSetCmd": [
        "queue_fold_set",
    ],
    "HomeGatewayQueueFoldSetResultEvent": [
        "queue_fold_set_result",
    ],
    "HomeGatewayRefusedEvent": [
        "refused",
    ],
    "HomeGatewaySeedBlockToggleCmd": [
        "seed_block_toggle",
    ],
    "HomeGatewaySeedBodyChunkEvent": [
        "seed_body_chunk",
    ],
    "HomeGatewaySeedBodyGetCmd": [
        "seed_body_get",
    ],
    "HomeGatewaySeedBodyFormat": [
        "attndoc",
        "markdown",
        "unknown",
    ],
    "HomeGatewaySeedBodyMismatchEvent": [
        "seed_body_mismatch",
    ],
    "HomeGatewaySeedChangedEvent": [
        "seed_changed",
    ],
    "HomeGatewayCheckState": [
        "confirmed",
        "open",
        "rejected",
        "reported",
        "unknown",
    ],
    "HomeGatewaySeedDetailEvent": [
        "seed_detail",
    ],
    "HomeGatewaySeedErrorEvent": [
        "seed_error",
    ],
    "HomeGatewaySeedGetCmd": [
        "seed_get",
    ],
    "HomeGatewaySeedLookupCmd": [
        "seed_lookup",
    ],
    "HomeGatewaySeedLookupResultEvent": [
        "seed_lookup_result",
    ],
    "HomeGatewaySeedMoveCmd": [
        "seed_move",
    ],
    "HomeGatewaySeedVerb": [
        "harvest",
        "park",
        "replant",
        "unknown",
        "wither",
    ],
    "HomeGatewaySeedNoteCommandCmd": [
        "seed_note",
    ],
    "HomeGatewaySeedResultEvent": [
        "seed_result",
    ],
    "HomeGatewaySeedWaitAction": [
        "cancel",
        "unknown",
        "wake_now",
    ],
    "HomeGatewaySeedWaitEndCommandCmd": [
        "seed_wait_end",
    ],
    "HomeGatewaySessionKind": [
        "chat",
        "terminal",
        "unknown",
    ],
    "HomeGatewaySessionState": [
        "idle",
        "launching",
        "needs_approval",
        "recoverable",
        "scheduled",
        "unknown",
        "waiting",
        "working",
    ],
    "HomeGatewaySessionCloseCmd": [
        "session_close",
    ],
    "HomeGatewaySessionCloseResultEvent": [
        "session_close_result",
    ],
    "HomeGatewaySessionFileUse": [
        "edited",
        "named",
        "shown",
        "unknown",
    ],
    "HomeGatewaySessionFilesCmd": [
        "session_files",
    ],
    "HomeGatewaySessionFilesResultEvent": [
        "session_files_result",
    ],
    "HomeGatewaySessionReopenCmd": [
        "session_reopen",
    ],
    "HomeGatewaySessionReopenResultEvent": [
        "session_reopen_result",
    ],
    "HomeGatewaySessionSettleCmd": [
        "session_settle",
    ],
    "HomeGatewaySessionSettleResultEvent": [
        "session_settle_result",
    ],
    "HomeGatewaySessionsEvent": [
        "sessions",
    ],
    "HomeGatewaySessionsClosedCmd": [
        "sessions_closed",
    ],
    "HomeGatewaySessionsClosedResultEvent": [
        "sessions_closed_result",
    ],
    "HomeGatewayShareDiscardCmd": [
        "share_discard",
    ],
    "HomeGatewayShareDiscardResultEvent": [
        "share_discard_result",
    ],
    "HomeGatewayShareFileCmd": [
        "share_file",
    ],
    "HomeGatewayShareFileResultEvent": [
        "share_file_result",
    ],
    "HomeGatewayShareSendCmd": [
        "share_send",
    ],
    "HomeGatewayShareSendResultEvent": [
        "share_send_result",
    ],
    "HomeGatewaySurfaceActionCmd": [
        "surface_action",
    ],
    "HomeGatewaySurfaceActionResultEvent": [
        "surface_action_result",
    ],
    "HomeGatewaySurfaceChangedEvent": [
        "surface_changed",
    ],
    "HomeGatewaySurfaceCloseCmd": [
        "surface_close",
    ],
    "HomeGatewaySurfaceOpenCmd": [
        "surface_open",
    ],
    "HomeGatewayUnservedEvent": [
        "unserved",
    ],
    "HomeGatewayWelcomeEvent": [
        "welcome",
    ],
    "SubmitPromptCmd": [
        "submit_prompt",
    ],
    "SubmitResultEvent": [
        "submit_result",
    ],
    "TerminalAttachCmd": [
        "terminal_attach",
    ],
    "TerminalCreditCmd": [
        "terminal_credit",
    ],
    "TerminalDetachCmd": [
        "terminal_detach",
    ],
    "TerminalEndedEvent": [
        "terminal_ended",
    ],
    "TerminalErrorEvent": [
        "terminal_error",
    ],
    "TerminalFocusCmd": [
        "terminal_focus",
    ],
    "TerminalInputCmd": [
        "terminal_input",
    ],
    "TerminalResizeCmd": [
        "terminal_resize",
    ],
    "TerminalResizedEvent": [
        "terminal_resized",
    ],
    "TerminalScreenEvent": [
        "terminal_screen",
    ],
};
