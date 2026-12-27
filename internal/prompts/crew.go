package prompts

func crewRecipient() Recipient {
	name := TextField("display_name", "Display name")
	home := TextField("home_dir", "Home dir")
	charter := FlagField("has_charter", "A charter exists")
	cwd := TextField("cwd", "Cwd")
	awareness := TextField("awareness_dirs", "Awareness dirs")
	handoff := TextField("handoff", "Handoff")
	older := TextField("older_handoffs", "Older handoffs")
	handoffsDirname := TextField("handoffs_dirname", "Handoffs dirname")
	holdings := ProducedBy(Trimmed(TextField("garden_holdings", "Rendered garden holdings, supplied by internal/crew.")), "crew/garden")

	heldSeeds := TextField("held_seeds", "Held seeds with their freshest handoff notes, one entry per blank-line-separated block.")
	heldTotal := TextField("held_total", "How many seeds the member holds; blank unless the list was cut.")
	heldLimit := TextField("held_limit", "How many held seeds this block lists.")
	plotReady := TextField("plot_ready", "One line per plot with its ready count.")
	gardenRead := FlagField("garden_read", "The garden was readable when the session started.")
	chief := FlagField("chief", "The member is its profile's Chief.")
	chiefNotebook := TextField("notebook_root", "The Chief's profile Notebook directory.")
	previousChief := TextField("previous_chief", "On the Chief's first day, the session that was the profile's Chief of Staff before the Chief was a crew member.")
	onboarding := FlagField("onboarding", "The Chief's onboarding is pending.")
	onboardingTour := FlagField("onboarding_tour", "The pending onboarding is the tour, for a user who used attn before the Chief.")
	chiefOnboarding := Use("crew.v2.chief-onboarding", "content/crew/v2/chief-onboarding.md",
		Bind("onboarding_path", Choose(Enabled(onboardingTour),
			Use("crew.v2.chief-onboarding-tour", "content/crew/v2/chief-onboarding-tour.md"),
			Use("crew.v2.chief-onboarding-full", "content/crew/v2/chief-onboarding-full.md"))))
	chiefGuidance := When(Enabled(chief), Compose(
		template("crew.v2.chief", "content/crew/v2/chief.md", chiefNotebook),
		When(Present(previousChief), toolsOr(template("crew.v2.chief-switchover-tools", "content/crew/v2/chief-switchover-tools.md", previousChief), template("crew.v2.chief-switchover", "content/crew/v2/chief-switchover.md", previousChief))),
		When(Enabled(onboarding), chiefOnboarding)))

	identity := template("crew.v2.identity", "content/crew/v2/identity.md", name, home)
	charterPath := TextField("charter_path", "Charter path")
	existingCharter := template("crew.v2.charter", "content/crew/v2/charter.md", charterPath)
	firstDay := toolsOr(template("crew.v2.first-day-tools", "content/crew/v2/first-day-tools.md", charterPath), template("crew.v2.first-day", "content/crew/v2/first-day.md", charterPath))
	launchDirectory := template("crew.cwd", "content/crew/cwd.md", cwd)
	awarenessDirectories := template("crew.awareness", "content/crew/awareness.md", awareness)
	launchContext := Compose(
		Join("", identity, Choose(Enabled(charter), existingCharter, firstDay), When(Present(cwd), launchDirectory), When(Present(awareness), awarenessDirectories)),
		toolsOr(Use("crew.v2.sessions-tools", "content/crew/v2/sessions-tools.md"), Use("crew.v2.sessions", "content/crew/v2/sessions.md")),
		Use("crew.v2.compaction", "content/crew/v2/compaction.md"))
	handoffName := TextField("handoff_name", "Handoff name")
	letter := template("crew.v2.letter", "content/crew/v2/letter.md", handoffName)
	olderLetters := template("crew.v2.older-letters", "content/crew/v2/older-letters.md", handoffsDirname)
	handoffsDir := TextField("handoffs_dir", "Handoffs dir")
	noLetter := Choose(Enabled(onboarding),
		template("crew.v2.no-letter-onboarding", "content/crew/v2/no-letter-onboarding.md", handoffsDir),
		template("crew.v2.no-letter", "content/crew/v2/no-letter.md", handoffsDir))
	closure := toolsOr(template("crew.v2.closure-tools", "content/crew/v2/closure-tools.md", handoffsDirname), template("crew.v2.closure", "content/crew/v2/closure.md", handoffsDirname))

	heldList := toolsOr(template("crew.v2.garden-tools", "content/crew/v2/garden-tools.md", heldSeeds), template("crew.v2.garden", "content/crew/v2/garden.md", heldSeeds))
	heldMore := toolsOr(template("crew.garden-more-tools", "content/crew/garden-more-tools.md", heldTotal, heldLimit), template("crew.garden-more", "content/crew/garden-more.md", heldTotal, heldLimit))
	plots := toolsOr(template("crew.garden-plots-tools", "content/crew/garden-plots-tools.md", plotReady), template("crew.garden-plots", "content/crew/garden-plots.md", plotReady))
	noHoldings := toolsOr(Use("crew.garden-empty-tools", "content/crew/garden-empty-tools.md"), Use("crew.garden-empty", "content/crew/garden-empty.md"))

	greeting := Use("crew.v2.new-session", "content/crew/v2/new-session.md")
	startCause := TextField("start_cause", "Rendered by inboxStartCause: the unread items that started this session, one per line. Blank when the user started it.")
	charterDecides := FlagField("charter_decides", "The member has a charter and is not the Chief or onboarding, so its charter decides what a session started for updates does.")
	switchAgent := TextField("agent", "Saved harness.")
	noteText, noteLimit, noteTotal, noteSeed := TextField("text", "Bounded note."), TextField("limit", "Priming budget in bytes."), TextField("total", "Original bytes."), TextField("seed", "Seed the note belongs to.")
	startedForItemsCharter := toolsOr(Use("crew.v2.started-for-items-charter-tools", "content/crew/v2/started-for-items-charter-tools.md"), Use("crew.v2.started-for-items-charter", "content/crew/v2/started-for-items-charter.md"))

	return Recipient{ID: "crew", Description: "Permanent crew member: launch identity and lifecycle messages.", Events: []Event{
		On("truncated-handoff", "message_fragment", "The adapter cuts the letter at a UTF-8 boundary; the catalog adds its full-file location.", template("crew.truncated-handoff", "content/crew/truncated-handoff.md", TextField("text", "Bounded letter."), TextField("limit", "Filing limit in bytes."), TextField("total", "Original bytes."), TextField("path", "Full letter path."))),
		On("trimmed-note", "message_fragment", "The adapter cuts a seed's handoff note at a UTF-8 boundary; the catalog adds the command for the whole note.", toolsOr(template("crew.trimmed-note-tools", "content/crew/trimmed-note-tools.md", noteText, noteLimit, noteTotal, noteSeed), template("crew.trimmed-note", "content/crew/trimmed-note.md", noteText, noteLimit, noteTotal, noteSeed))),
		On("garden", "message_fragment", "rust/attn-garden/src/crew/priming.rs: the seeds the member holds. The adapter reads the garden, applies the held-seed tripwire and bounds each handoff note.",
			When(Enabled(gardenRead),
				Choose(Present(heldSeeds),
					Compose(heldList, When(Present(heldTotal), heldMore), When(Present(plotReady), plots)),
					noHoldings))),
		On("priming", "launch_instructions", "rust/attn-garden/src/crew/priming.rs: appended to launch instructions. The adapter prepares paths, display name and bounded handoff text.",
			Compose(
				launchContext,
				toolsOr(Use("crew.v2.operating-model-tools", "content/crew/v2/operating-model-tools.md"), Use("crew.v2.operating-model", "content/crew/v2/operating-model.md")),
				chiefGuidance,
				Choose(Present(handoff),
					Compose(Join("", letter, When(Present(older), olderLetters)), Input(handoff)),
					noLetter),
				When(Present(holdings), Input(holdings)),
				closure)),
		On("new-session", "user_message", "crew_start.go: the session's first message.", Choose(Present(startCause),
			Compose(toolsOr(template("crew.started-for-items-tools", "content/crew/started-for-items-tools.md", startCause), template("crew.started-for-items", "content/crew/started-for-items.md", startCause)), Choose(Enabled(charterDecides), startedForItemsCharter, greeting)),
			greeting)),
		On("successor", "user_message", "crew_handoff.go: successor on a new harness after crew apply.", Use("crew.v2.successor", "content/crew/v2/successor.md")),
		On("close-requested", "user_message", "crew_close.go: the user asked the member to close.", toolsOr(Use("crew.close-requested-tools", "content/crew/close-requested-tools.md"), Use("crew.close-requested", "content/crew/close-requested.md"))),
		On("home-move-ended", "inbox_content", "home_move_wrap_up.go: mail to a profile's Chief once a move that closed it or stopped a run ends, on the machine that is then the home. Its arrival starts the Chief.",
			Compose(
				Choose(Enabled(homeMoved),
					template("crew.home-moved", "content/crew/home-moved.md", moveFrom, moveTo),
					template("crew.home-stayed", "content/crew/home-stayed.md", moveFrom, moveTo)),
				When(Present(stoppedRuns), toolsOr(template("crew.home-move-stopped-runs-tools", "content/crew/home-move-stopped-runs-tools.md", stoppedRuns), template("crew.home-move-stopped-runs", "content/crew/home-move-stopped-runs.md", stoppedRuns))))),
		On("settings-applied", "user_message", "crew_apply.go: the member's session reloaded in place with its saved settings.", Use("crew.settings-applied", "content/crew/settings-applied.md", Bind("charter_path", Input(TextField("charter_path", "Charter path."))))),
		On("switch-requested", "user_message", "crew_apply.go: the member's saved harness differs from its running session.", toolsOr(Use("crew.switch-requested-tools", "content/crew/switch-requested-tools.md", Bind("agent", Input(switchAgent))), Use("crew.switch-requested", "content/crew/switch-requested.md", Bind("agent", Input(switchAgent))))),
	}}
}

var (
	moveFrom    = TextField("from", "The machine the home was on when the move began.")
	moveTo      = TextField("to", "The machine the move took, or would have taken, the home to.")
	homeMoved   = FlagField("moved", "The move ended with the home on the target; otherwise it was cancelled or rolled back.")
	stoppedRuns = TextField("runs", "The stopped runs, one per line: automation name and id, run and session.")
)
