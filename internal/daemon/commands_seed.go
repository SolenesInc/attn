package daemon

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) seedCommands() map[string]command.Handler {
	handlers := map[string]command.Handler{
		"seed search": command.Typed(d.runSeedSearch),
		"seed plant":  command.Typed(d.runSeedPlant),
		"seed plot":   command.Typed(d.runSeedPlot),
		"seed link": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedLinkArgs) (any, error) {
			return d.runSeedLink(c, a.A, a.Relation, a.B, false)
		}),
		"seed unlink": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedUnlinkArgs) (any, error) {
			return d.runSeedLink(c, a.A, a.Relation, a.B, true)
		}),
		"seed ready": command.Typed(d.runSeedReady),
		"seed ls":    command.Typed(d.runSeedList),
		"seed show":  command.Typed(d.runSeedShow),
		"seed notes": command.Typed(d.runSeedNotes),
		"seed prime": command.Typed(d.runSeedPrime),
		"seed guide": command.Typed(d.runSeedGuide),
		"seed tend": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedTendArgs) (any, error) {
			return d.runSeedMove(c, "tend", a.Seed, a.Reason, a.For, a.Force)
		}),
		"seed note": command.Typed(d.runSeedNote),
		"seed park": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedParkArgs) (any, error) {
			return d.runSeedMove(c, "park", a.Seed, a.Reason, "", a.Force)
		}),
		"seed replant": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedReplantArgs) (any, error) {
			return d.runSeedMove(c, "replant", a.Seed, a.Reason, "", a.Force)
		}),
		"seed wither": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedWitherArgs) (any, error) {
			return d.runSeedMove(c, "wither", a.Seed, a.Reason, "", a.Force)
		}),
		"seed send-to-chief": command.Typed(d.runSeedSendToChief),
		"seed harvest":       command.Typed(d.runSeedHarvest),
		"seed watch": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedWatchArgs) (any, error) {
			return d.runSeedWatch(c, a.Seed, false)
		}),
		"seed unwatch": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedUnwatchArgs) (any, error) {
			return d.runSeedWatch(c, a.Seed, true)
		}),
		"seed wait":          command.Typed(d.runSeedWait),
		"seed export":        command.Typed(d.runSeedExport),
		"seed edit":          command.Typed(d.runSeedEdit),
		"seed patch":         command.Typed(d.runSeedPatch),
		"seed rollback":      command.Typed(d.runSeedRollback),
		"seed authorization": command.Typed(d.runSeedAuthorization),
		"seed attach": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedAttachArgs) (any, error) {
			var found callerFound
			if a.Mode != "" && a.Repo == "" && a.Notebook == "" && a.URL == "" {
				var err error
				if a.Path, found, err = d.callerPath(ctx, c, callerFile("path", a.Path)); err != nil {
					return nil, err
				}
			}
			return found.explain(d.runAttachOrDetach(ctx, c, "attach", attachArgs{a.Seed, a.Path, a.Repo, a.Notebook, a.URL, a.Mode, "", false, a.Note}))
		}),
		"seed detach": command.Typed(func(ctx context.Context, c command.Caller, a command.SeedDetachArgs) (any, error) {
			to, _, err := d.callerPath(ctx, c, callerDestination("to", a.To))
			if err != nil {
				return nil, err
			}
			return d.runAttachOrDetach(ctx, c, "detach", attachArgs{a.Seed, a.Path, a.Repo, a.Notebook, a.URL, "", to, a.Reference, a.Note})
		}),
		"seed bed ls":     command.Typed(d.runSeedBedLs),
		"seed bed add":    command.Typed(d.runSeedBedAdd),
		"seed bed set":    command.Typed(d.runSeedBedSet),
		"seed bed rm":     command.Typed(d.runSeedBedRm),
		"seed bed assign": command.Typed(d.runSeedBedAssign),
		"seed pulse":      command.Typed(d.runSeedPulse),
	}
	for _, verb := range []string{"add", "edit", "remove", "restore", "report", "confirm", "reject", "uncheck", "reopen"} {
		handlers["seed check "+verb] = d.checkCommand(verb)
	}
	return handlers
}

func gardenScope(c command.Caller) (*protocol.SessionID, *string) {
	var session *protocol.SessionID
	if c.Session != "" {
		session = protocol.Ptr(c.Session)
	}
	var profile *string
	if c.Profile != "" {
		profile = protocol.Ptr(c.Profile)
	}
	return session, profile
}

func optionalText(value string) *string {
	if value == "" {
		return nil
	}
	return &value
}

func optionalTrue(value bool) *bool {
	if !value {
		return nil
	}
	return protocol.Ptr(true)
}

func bookmark(since *int64) (*int, error) {
	if since == nil {
		return nil, nil
	}
	if *since < 0 {
		return nil, command.Refuse(command.CodeBadBookmark, "{since} %d is not a bookmark; pass the number a read printed on its bookmark line", *since)
	}
	return protocol.Ptr(int(*since)), nil
}

func (d *Daemon) scoped(msg any, cmd string) error {
	return d.scopeGardenRequest(cmd, msg, "")
}

func (d *Daemon) scopedFor(c command.Caller, msg any, cmd string) error {
	selected := ""
	if c.Principal == command.PrincipalClient {
		selected = c.Profile
	}
	return hidingOtherProfiles(d.callerActor(c), d.scopeGardenRequestWithArchive(cmd, msg, selected, c.Principal != command.PrincipalClient))
}

func (d *Daemon) runSeedSearch(_ context.Context, c command.Caller, args command.SeedSearchArgs) (any, error) {
	msg := seedSearchRequest{Cmd: cmdSeedSearch, Query: args.Query}
	if args.Limit != nil && *args.Limit != 0 {
		msg.Limit = protocol.Ptr(int(*args.Limit))
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedSearch(&msg)
}

func plantChecks(raw []string) []protocol.SeedCheckDefinition {
	checks := make([]protocol.SeedCheckDefinition, 0, len(raw))
	for _, entry := range raw {
		definition := protocol.SeedCheckDefinition{Text: strings.TrimSpace(entry)}
		if id, text, ok := strings.Cut(entry, "="); ok {
			id = strings.ToUpper(strings.TrimSpace(id))
			if garden.ValidateCheckID(id) == nil {
				definition.ID = protocol.Ptr(id)
				definition.Text = strings.TrimSpace(text)
			}
		}
		checks = append(checks, definition)
	}
	return checks
}

func (d *Daemon) runSeedPlant(ctx context.Context, c command.Caller, args command.SeedPlantArgs) (any, error) {
	msg := seedPlantRequest{
		Cmd:             cmdSeedPlant,
		Title:           args.Title,
		Checks:          plantChecks(args.Checks),
		Body:            optionalText(args.Body),
		Bed:             optionalText(strings.TrimSpace(args.Bed)),
		CallerDirectory: optionalText(strings.TrimSpace(c.Directory)),
		PartOf:          optionalText(strings.TrimSpace(args.PartOf)),
		DiscoveredFrom:  optionalText(strings.TrimSpace(args.DiscoveredFrom)),
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedPlant(ctx, &msg, d.callerActor(c))
}

type plotPayload struct {
	Title          string                         `json:"title"`
	Body           string                         `json:"body"`
	Bed            string                         `json:"bed"`
	PartOf         string                         `json:"part_of"`
	DiscoveredFrom string                         `json:"discovered_from"`
	Checks         []protocol.SeedCheckDefinition `json:"checks"`
	Children       []struct {
		Title  string                         `json:"title"`
		Body   string                         `json:"body"`
		Checks []protocol.SeedCheckDefinition `json:"checks"`
		After  []string                       `json:"after"`
	} `json:"children"`
}

func decodeStrict(raw json.RawMessage, into any) error {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.DisallowUnknownFields()
	return decoder.Decode(into)
}

func (d *Daemon) runSeedPlot(ctx context.Context, c command.Caller, args command.SeedPlotArgs) (any, error) {
	var plot plotPayload
	if err := decodeStrict(args.Plot, &plot); err != nil {
		return nil, command.Refuse(command.CodeNotAPlot, "this is not a plot payload: %v", err)
	}
	msg := seedPlotRequest{
		Cmd:             cmdSeedPlot,
		Title:           plot.Title,
		Checks:          plot.Checks,
		Body:            optionalText(plot.Body),
		Bed:             optionalText(strings.TrimSpace(plot.Bed)),
		CallerDirectory: optionalText(strings.TrimSpace(c.Directory)),
		PartOf:          optionalText(plot.PartOf),
		DiscoveredFrom:  optionalText(plot.DiscoveredFrom),
		Children:        []seedPlotChild{},
	}
	for _, child := range plot.Children {
		msg.Children = append(msg.Children, seedPlotChild{Title: child.Title, Body: optionalText(child.Body), Checks: child.Checks, After: child.After})
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedPlot(ctx, &msg, d.callerActor(c))
}

func (d *Daemon) runSeedLink(c command.Caller, a, relation, b string, unlink bool) (any, error) {
	msg := seedLinkRequest{Cmd: cmdSeedLink, SeedID: a, Kind: relation, ToSeedID: b, Unlink: optionalTrue(unlink)}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedLink(&msg, d.callerActor(c))
}

func parseWindow(raw string) (time.Duration, error) {
	if window, err := protocol.ParseDuration(raw); err == nil && window > 0 {
		return window, nil
	}
	return 0, command.Refuse(command.CodeBadWindow, "%s is not a window; say it like 72h or 14d", strconv.Quote(raw))
}

func (d *Daemon) runSeedList(_ context.Context, c command.Caller, args command.SeedLsArgs) (any, error) {
	plot := strings.TrimSpace(args.Plot)
	bed := strings.TrimSpace(args.Bed)
	if !args.Stale && args.Window != "" {
		return nil, command.Refuse(command.CodeWindowWithoutStale, "{window} is the stale window; it only means something with {stale}")
	}
	if plot != "" && args.Stale {
		return nil, command.Refuse(command.CodePlotAndStale, "{plot} lists every child of the plot and {stale} narrows the whole garden; pass one of them")
	}
	if args.Waiting && (plot != "" || args.Stale) {
		return nil, command.Refuse(command.CodeWaitingWithScope, "{waiting} narrows the whole garden to seeds with an open wait; pass it without {plot} or {stale}")
	}
	if bed != "" && plot != "" {
		return nil, command.Refuse(command.CodeBedWithPlot, "{plot} lists every child of one plot and {bed} filters across beds; pass one of them")
	}
	msg := seedListRequest{Cmd: cmdSeedList, Bed: optionalText(bed)}
	switch {
	case plot != "":
		msg.Plot = protocol.Ptr(plot)
	case args.Waiting:
		msg.Waiting = protocol.Ptr(true)
	default:
		msg.Stale = optionalTrue(args.Stale)
		if raw := strings.TrimSpace(args.Window); raw != "" {
			window, err := parseWindow(raw)
			if err != nil {
				return nil, err
			}
			if seconds := int(window / time.Second); seconds > 0 {
				msg.StaleWindowSeconds = protocol.Ptr(seconds)
			}
		}
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedList(&msg)
}

func (d *Daemon) runSeedShow(ctx context.Context, c command.Caller, args command.SeedShowArgs) (any, error) {
	if args.Since != nil && args.Section != "" {
		return nil, command.Refuse(command.CodeSinceAndSection, "{since} reads log entries and {section} reads the body; pass one")
	}
	if args.Since != nil && args.Blocks {
		return nil, command.Refuse(command.CodeSinceAndBlocks, "{since} reads log entries and {blocks} annotates the body; pass one")
	}
	since, err := bookmark(args.Since)
	if err != nil {
		return nil, err
	}
	shown, err := d.showFor(ctx, c, args.Seed, since)
	if err != nil {
		return nil, err
	}
	if args.Blocks {
		sb, sbErr := d.readSeedBodyDoc(shown.Seed.ID)
		if sbErr != nil {
			return nil, gardenFailure("show", sbErr)
		}
		doc := sb.ResolveDoc()
		if args.Section == "" {
			proj, pErr := attndoc.ProjectMarkdown(doc, attndoc.ProjectOpts{Blocks: true})
			if pErr != nil {
				return nil, gardenFailure("show", pErr)
			}
			shown.Seed.Body = proj.Markdown
			d.consumeSeedBell(c.Session, shown.Seed.ID)
			return shown, nil
		}
		proj, pErr := attndoc.ProjectMarkdown(doc, attndoc.ProjectOpts{Blocks: true, Section: args.Section})
		if pErr == nil {
			return fmt.Sprintf("%s  %s\n\n%s\n", shown.Seed.ID, shown.Seed.Title, strings.TrimRight(proj.Markdown, "\n")), nil
		}
		part, sErr := garden.Section(shown.Seed.Body, args.Section)
		if sErr != nil {
			return nil, gardenFailure("show", sErr)
		}
		return fmt.Sprintf("%s  %s\n\n%s\n", shown.Seed.ID, shown.Seed.Title, part), nil
	}
	if args.Section == "" {
		d.consumeSeedBell(c.Session, shown.Seed.ID)
		return shown, nil
	}
	part, err := garden.Section(shown.Seed.Body, args.Section)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", shown.Seed.ID, err)
	}
	return shown.Seed.ID + "  " + shown.Seed.Title + "\n\n" + part + "\n", nil
}

func (d *Daemon) showFor(ctx context.Context, c command.Caller, seed string, since *int) (*protocol.SeedShowResult, error) {
	msg := seedShowRequest{Cmd: cmdSeedShow, SeedID: seed, Since: since}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedShow(ctx, &msg)
}

func (d *Daemon) runSeedNotes(_ context.Context, c command.Caller, args command.SeedNotesArgs) (any, error) {
	since, err := bookmark(args.Since)
	if err != nil {
		return nil, err
	}
	msg := seedNotesRequest{Cmd: cmdSeedNotes, SeedID: args.Seed, Since: since, Kind: optionalText(strings.TrimSpace(args.Kind))}
	if args.Limit != nil && *args.Limit > 0 {
		msg.Limit = protocol.Ptr(int(*args.Limit))
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedNotesRead(&msg)
}

func (d *Daemon) runSeedNote(_ context.Context, c command.Caller, args command.SeedNoteArgs) (any, error) {
	msg := protocol.SeedNoteMessage{Cmd: protocol.CmdSeedNote, SeedID: args.Seed, Body: args.Text, Ring: optionalTrue(args.Ring)}
	if args.Handoff {
		msg.Kind = protocol.Ptr(string(garden.NoteKindHandoff))
	}
	return d.noteFor(c, &msg)
}

func (d *Daemon) noteFor(c command.Caller, msg *protocol.SeedNoteMessage) (*protocol.SeedNoteResult, error) {
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedNote(msg, d.callerActor(c))
}

func (d *Daemon) runSeedReady(_ context.Context, c command.Caller, args command.SeedReadyArgs) (any, error) {
	msg := seedReadyRequest{Cmd: cmdSeedReady, Plot: optionalText(strings.TrimSpace(args.Plot)), All: optionalTrue(args.All)}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scoped(&msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedReady(&msg)
}

func (d *Daemon) runSeedPrime(ctx context.Context, c command.Caller, _ command.SeedPrimeArgs) (any, error) {
	return d.runSeedReady(ctx, c, command.SeedReadyArgs{})
}

func (d *Daemon) runSeedGuide(context.Context, command.Caller, command.SeedGuideArgs) (any, error) {
	guide, err := prompts.Builtin().Render("authoring-agent", "seed-guide", nil)
	if err != nil {
		return nil, err
	}
	return command.Teaching(guide.Text), nil
}

func (d *Daemon) runSeedMove(c command.Caller, verb, seed, reason, assignee string, force bool) (any, error) {
	msg := protocol.SeedTransitionMessage{Cmd: protocol.CmdSeedTransition, SeedID: seed, Verb: verb, Assignee: optionalText(strings.TrimSpace(assignee)), Force: optionalTrue(force)}
	if reason != "" {
		msg.Reason = protocol.Ptr(reason)
	}
	return d.moveFor(c, &msg)
}

func (d *Daemon) moveFor(c command.Caller, msg *protocol.SeedTransitionMessage) (*protocol.SeedTransitionResult, error) {
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedTransition(msg, d.callerActor(c))
}

func pullRequestURLProblem(raw string) string {
	trimmed := strings.TrimSpace(raw)
	const shape = "pull request url must be an https repository pull URL"
	rest, ok := strings.CutPrefix(trimmed, "https://")
	if !ok || !strings.Contains(rest, "/") || strings.ContainsFunc(trimmed, func(r rune) bool { return r == ' ' || r == '\t' || r == '\n' || r == '\r' }) || strings.ContainsAny(rest, "?#") {
		return shape
	}
	host, path, _ := strings.Cut(rest, "/")
	if host == "" || strings.ContainsAny(host, "@:") {
		return shape
	}
	parts := strings.Split(strings.Trim(path, "/"), "/")
	if len(parts) != 4 || parts[2] != "pull" {
		return "pull request url path must be /owner/repository/pull/number"
	}
	for _, part := range parts {
		if part == "" || strings.Contains(part, "%") {
			return "pull request url contains an invalid path component"
		}
	}
	if number, err := strconv.ParseInt(parts[3], 10, 64); err != nil || number <= 0 {
		return "pull request url number must be positive"
	}
	return ""
}

func (d *Daemon) runSeedHarvest(_ context.Context, c command.Caller, args command.SeedHarvestArgs) (any, error) {
	msg := protocol.SeedTransitionMessage{Cmd: protocol.CmdSeedTransition, SeedID: args.Seed, Verb: string(garden.VerbHarvest), Force: optionalTrue(args.Force), Reason: optionalText(args.Reason)}
	switch {
	case !args.WhenMerged && !args.Clear:
		if args.PR != "" {
			return nil, command.Refuse(command.CodePRWithoutWhenMerged, "{pr} names the pull request whose merge harvests the seed, so it comes only with {when_merged}")
		}
	case !args.WhenMerged:
		return nil, command.Refuse(command.CodeClearWithoutWhenMerged, "{clear} disarms harvest-on-merge; say the whole thing: `{attn seed harvest <id> --when-merged --clear}`")
	case args.Clear:
		if args.Reason != "" {
			return nil, command.Refuse(command.CodeClearWithReason, "{clear} takes no reason; put it on the log with `{attn seed note <id> -m \"…\"}`")
		}
		if args.PR != "" {
			return nil, command.Refuse(command.CodeClearWithPR, "{clear} disarms harvest-on-merge, so it takes no {pr}")
		}
		msg.ClearHarvestWhen = protocol.Ptr(true)
	default:
		if args.PR != "" {
			if problem := pullRequestURLProblem(args.PR); problem != "" {
				return nil, command.Refuse(command.CodeNotAPRURL, "%s is not a pull request url: %s", strconv.Quote(args.PR), problem)
			}
		}
		msg.WhenMerged = &protocol.SeedHarvestWhenMerged{PullRequestURL: optionalText(args.PR)}
	}
	return d.moveFor(c, &msg)
}

func (d *Daemon) runSeedSendToChief(ctx context.Context, c command.Caller, args command.SeedSendToChiefArgs) (any, error) {
	shown, err := d.showFor(ctx, c, strings.TrimSpace(args.Seed), nil)
	if err != nil {
		return nil, err
	}
	msg := protocol.SeedSendToChiefMessage{Cmd: protocol.CmdSeedSendToChief, SeedID: shown.Seed.ID, ExpectedRev: shown.Seed.Rev, Guidance: optionalText(strings.TrimSpace(args.Guidance))}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	result, err := d.sendSeedToChief(&msg, protocol.Deref(msg.ProfileID), d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("send-to-chief", err)
	}
	return result, nil
}

type checkArgs struct {
	Seed      string   `json:"seed"`
	ID        string   `json:"id"`
	Statement string   `json:"statement"`
	Reason    string   `json:"reason"`
	Summary   string   `json:"summary"`
	Detail    string   `json:"detail"`
	How       string   `json:"how"`
	Proof     string   `json:"proof"`
	Evidence  []string `json:"evidence"`
	Commit    string   `json:"commit"`
	Shared    bool     `json:"shared"`
	Ring      bool     `json:"ring"`
}

func (d *Daemon) checkCommand(verb string) command.Handler {
	run := func(ctx context.Context, c command.Caller, args checkArgs) (any, error) {
		return d.runSeedCheck(ctx, c, verb, args)
	}
	switch verb {
	case "add":
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckAddArgs) (any, error) {
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, Statement: a.Statement, Shared: a.Shared, Ring: a.Ring})
		})
	case "edit":
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckEditArgs) (any, error) {
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, Statement: a.Statement, Ring: a.Ring})
		})
	case "report":
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckReportArgs) (any, error) {
			var problems []string
			if _, err := garden.ParseReportText(strings.TrimSpace(a.Summary + "\n" + a.Detail)); err != nil {
				problems = append(problems, protocol.MentionedText(err))
			}
			found, err := d.askCallersMachine(ctx, c, callerAsk{evidence: a.Evidence, commit: strings.TrimSpace(a.Commit)})
			if err == nil {
				err = refuseCallerProblems(append(problems, found.Problems...))
			}
			if err != nil {
				return nil, err
			}
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, Summary: a.Summary, Detail: a.Detail, Evidence: found.Evidence, Commit: protocol.Deref(found.Commit), Ring: a.Ring})
		})
	case "confirm":
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckConfirmArgs) (any, error) {
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, How: a.How, Ring: a.Ring})
		})
	case "reject":
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckRejectArgs) (any, error) {
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, Proof: a.Proof, Ring: a.Ring})
		})
	default:
		return command.Typed(func(ctx context.Context, c command.Caller, a command.SeedCheckRemoveArgs) (any, error) {
			return run(ctx, c, checkArgs{Seed: a.Seed, ID: a.ID, Reason: a.Reason, Ring: a.Ring})
		})
	}
}

func (d *Daemon) runSeedCheck(ctx context.Context, c command.Caller, verb string, args checkArgs) (any, error) {
	defines := verb == "add" || verb == "edit"
	if defines && args.ID != "" && garden.ValidateCheckID(strings.ToUpper(args.ID)) != nil {
		return nil, command.Refuse(command.CodeNotACheckID, "%s is not a check id; the statement goes in {statement}", strconv.Quote(args.ID))
	}
	msg := protocol.SeedCheckMessage{Cmd: protocol.CmdSeedCheck, SeedID: args.Seed, Verb: verb, Shared: optionalTrue(args.Shared), Ring: optionalTrue(args.Ring)}
	if args.ID != "" {
		msg.CheckID = protocol.Ptr(strings.ToUpper(args.ID))
	}
	text := args.Statement + args.Reason + args.How + args.Proof + args.Summary
	if args.Detail != "" {
		text += "\n" + args.Detail
	}
	text = strings.TrimSpace(text)
	switch {
	case defines && text == "":
		return nil, command.Refuse(command.CodeNeedsStatement, "needs the statement in {statement}: what this seed must prove")
	case defines:
		msg.Text = protocol.Ptr(text)
	case text != "":
		msg.Summary = protocol.Ptr(text)
	}
	msg.Commit = optionalText(args.Commit)
	for _, evidence := range args.Evidence {
		if filepath.IsAbs(evidence) {
			msg.EvidenceFiles = append(msg.EvidenceFiles, evidence)
		} else {
			msg.Evidence = append(msg.Evidence, evidence)
		}
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	outcome, err := d.applySeedCheck(ctx, &msg, d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("check", err)
	}
	return &protocol.SeedCheckResult{Seed: outcome.seed, CheckID: outcome.checkID, Note: outcome.note, RingRecipients: outcome.ringRecipients, Attached: outcome.attached, LiveDelegate: outcome.liveDelegate}, nil
}

func (d *Daemon) runSeedWatch(c command.Caller, seed string, unwatch bool) (any, error) {
	msg := seedWatchRequest{Cmd: cmdSeedWatch, SeedID: seed, SourceSessionID: c.Session, Unwatch: optionalTrue(unwatch)}
	_, msg.ProfileID = gardenScope(c)
	if err := d.scoped(&msg, msg.Cmd); err != nil {
		return nil, err
	}
	return d.seedWatch(&msg)
}

func (d *Daemon) runSeedWait(_ context.Context, c command.Caller, args command.SeedWaitArgs) (any, error) {
	note := strings.TrimSpace(args.Next)
	hasWaitFields := note != "" || args.Stay || args.In != "" || args.At != "" || len(args.SeedCloses) > 0 || len(args.PullRequests) > 0
	switch {
	case args.Clear && (args.WakeNow || hasWaitFields):
		return nil, command.Refuse(command.CodeClearWithWait, "{clear} takes no {wake_now}, note, deadline, condition or {stay}")
	case args.WakeNow && hasWaitFields:
		return nil, command.Refuse(command.CodeWakeNowWithWait, "{wake_now} takes no note, deadline, condition or {stay}")
	case args.In != "" && args.At != "":
		return nil, command.Refuse(command.CodeInAndAt, "pass {in} or {at}, not both")
	case !args.Clear && !args.WakeNow && args.In == "" && args.At == "":
		return nil, command.Refuse(command.CodeNeedsDeadline, "every wait has a deadline: pass {in} or {at}")
	case !args.Clear && !args.WakeNow && note == "":
		return nil, command.Refuse(command.CodeNeedsNext, "{next} says what to do when the wait ends")
	}
	msg := seedWaitRequest{Cmd: cmdSeedWait, SeedID: args.Seed, Stay: args.Stay, Clear: args.Clear, WakeNow: args.WakeNow, PullRequestURLs: args.PullRequests,
		WaitRequest: garden.WaitRequest{Note: note, In: args.In, At: args.At, SeedCloses: args.SeedCloses}}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	result, closeSelf, err := d.seedWaitRequest(&msg, d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("wait", err)
	}
	if closeSelf == nil {
		return result, nil
	}
	closed, closing, refusal := d.beginAgentClose(closeSelf)
	if refusal != nil {
		return nil, fmt.Errorf("%s waits, but the session did not close: %s", result.Seed.ID, refusal.message)
	}
	result.Close = closed
	if protocol.Deref(closed.PendingCompact) {
		return result, nil
	}
	return command.Then{Result: result, After: func() { d.finishSessionClose(closed.TargetSessionID, closing) }}, nil
}

func (d *Daemon) runSeedExport(ctx context.Context, c command.Caller, args command.SeedExportArgs) (any, error) {
	shown, err := d.showFor(ctx, c, args.Seed, nil)
	if err != nil {
		return nil, err
	}
	sb, err := d.readSeedBodyDoc(shown.Seed.ID)
	if err != nil {
		return nil, gardenFailure("export", err)
	}
	text := sb.Stamp(shown.Seed.ID)
	return &protocol.SeedExportResult{SeedID: shown.Seed.ID, Bytes: len(text), Text: protocol.Ptr(text)}, nil
}

func editRecipe(id string) string {
	return fmt.Sprintf("pass {old}/{new} for a targeted edit, or export first: {attn seed export %s}, edit it, then {attn seed edit %s -m - < %s.md}", id, id, id)
}

type stampedBody struct {
	seedID     string
	bodySHA256 string
	body       string
}

func parseStampedBody(text string) (stampedBody, bool) {
	line, body, found := strings.Cut(text, "\n")
	inner, opened := strings.CutPrefix(strings.TrimSuffix(line, "\r"), "<!-- attn-seed ")
	inner, closed := strings.CutSuffix(inner, " -->")
	seedID, hash, named := strings.Cut(inner, " body-sha256 ")
	if !found || !opened || !closed || !named || seedID == "" || strings.ContainsAny(seedID, " \t") || !isBodySHA256(hash) {
		return stampedBody{}, false
	}
	return stampedBody{seedID: seedID, bodySHA256: hash, body: body}, true
}

func isBodySHA256(hash string) bool {
	return len(hash) == sha256.Size*2 && strings.Trim(hash, "0123456789abcdef") == ""
}

func replaceUniquePassage(body, old, replacement string) (string, error) {
	switch strings.Count(body, old) {
	case 0:
		return "", attndoc.ErrPassageNotFound
	case 1:
		return strings.Replace(body, old, replacement, 1), nil
	default:
		return "", attndoc.ErrPassageNotUnique
	}
}

func (d *Daemon) seedEditPreview(seed garden.Seed, docRow docstore.Document, current garden.SeedBody, currentStamp, preview string, opsApplied *int) *protocol.SeedEditResult {
	latest, _ := d.latestSeedBodyVersion(seed.ID)
	return &protocol.SeedEditResult{
		Seed:          d.seedWire(seed, docRow),
		BodyVersion:   latest.Version,
		PreviousBytes: len(current.Body),
		NewBytes:      len(preview),
		DryRun:        protocol.Ptr(true),
		Preview:       protocol.Ptr(preview),
		Stamp:         protocol.Ptr(currentStamp),
		OpsApplied:    opsApplied,
	}
}

func (d *Daemon) runSeedEdit(_ context.Context, c command.Caller, args command.SeedEditArgs) (any, error) {
	hasOld := args.Old != ""
	hasBody := args.Body != ""
	if hasOld && hasBody {
		return nil, command.Refuse(command.CodeOldAndBody, "pass {old}/{new} or {body}, not both")
	}
	if !hasOld && !hasBody {
		return nil, command.Refuse(command.CodeNotExported, "%s", editRecipe(args.Seed))
	}
	msg := seedEditRequest{Cmd: cmdSeedEdit, SeedID: args.Seed, Note: protocol.Ptr(args.Note)}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	seed, docRow, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, gardenFailure("edit", err)
	}
	currentSB, err := d.readSeedBodyDoc(seed.ID)
	if err != nil {
		return nil, gardenFailure("edit", err)
	}
	currentStamp := currentSB.SHA256()
	useBlockDoc := currentSB.HasDoc() || d.on(setting.AttnDocsEnabled) || d.hasOpenSeedBlockDoc(seed.ProfileID, seed.ID)

	if hasOld {
		if wantStamp := strings.TrimSpace(args.Stamp); wantStamp != "" && wantStamp != currentStamp {
			return nil, command.Refuse(command.CodeStaleStamp, "seed %s changed (expected stamp %s, current %s)", seed.ID, wantStamp, currentStamp)
		}
		if !useBlockDoc {
			next, replaceErr := replaceUniquePassage(currentSB.Body, args.Old, protocol.Deref(args.New))
			if replaceErr != nil {
				return nil, mapAttnDocCommandError(seed.ID, replaceErr)
			}
			if err := garden.ValidateBodyEdit(next); err != nil {
				return nil, command.Refuse(command.CodeInvalidBody, "%s", protocol.MentionedText(err))
			}
			if args.DryRun {
				return d.seedEditPreview(seed, docRow, currentSB, currentStamp, next, nil), nil
			}
			msg.Body, msg.BaseBodySHA256 = next, currentStamp
			result, err := d.applySeedBodyEdit(&msg, d.callerActor(c))
			if err != nil {
				var conflict seedBodyConflictError
				if errors.As(err, &conflict) {
					return nil, command.Refuse(command.CodeStaleStamp, "%s", protocol.MentionedText(err))
				}
				return nil, gardenFailure("edit", err)
			}
			nextDoc := seedBackingDoc(garden.SeedBody{Body: next})
			d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, seedBackingHash(currentSB), attndoc.PlanDocDiff(seedBackingDoc(currentSB), nextDoc), nextDoc, d.sessionAuthor(c.Session), strings.TrimSpace(args.Note))
			return result, nil
		}
		baseDoc := seedBackingDoc(currentSB)
		ops, planErr := attndoc.PlanStrReplace(baseDoc, args.Old, protocol.Deref(args.New), attndoc.Guard{AllowDelete: args.AllowDelete})
		var nextDoc attndoc.Doc
		var committed []attndoc.Op
		if planErr != nil {
			if !currentSB.HasDoc() && errors.Is(planErr, attndoc.ErrPassageNotFound) {
				next, replaceErr := replaceUniquePassage(currentSB.Body, args.Old, protocol.Deref(args.New))
				if replaceErr != nil {
					return nil, mapAttnDocCommandError(seed.ID, replaceErr)
				}
				nextDoc = seedBackingDoc(garden.SeedBody{Body: next})
				committed = attndoc.PlanDocDiff(baseDoc, nextDoc)
			} else {
				return nil, mapAttnDocCommandError(seed.ID, planErr)
			}
		} else {
			var applyErr error
			nextDoc, committed, applyErr = attndoc.ApplyOps(baseDoc, ops)
			if applyErr != nil {
				return nil, mapAttnDocCommandError(seed.ID, applyErr)
			}
		}
		if err := garden.ValidateBodyEditDoc(nextDoc); err != nil {
			return nil, command.Refuse(command.CodeInvalidBody, "%s", protocol.MentionedText(err))
		}
		exported := attndoc.ExportMarkdown(nextDoc)
		if args.DryRun {
			return d.seedEditPreview(seed, docRow, currentSB, currentStamp, exported, protocol.Ptr(len(committed))), nil
		}
		msg.Body = exported
		msg.Doc = &nextDoc
		msg.BaseBodySHA256 = currentStamp
		result, err := d.applySeedBodyEdit(&msg, d.callerActor(c))
		if err != nil {
			var conflict seedBodyConflictError
			if errors.As(err, &conflict) {
				return nil, command.Refuse(command.CodeStaleStamp, "%s", protocol.MentionedText(err))
			}
			return nil, gardenFailure("edit", err)
		}
		result.OpsApplied = protocol.Ptr(len(committed))
		d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, seedBackingHash(currentSB), committed, nextDoc, d.sessionAuthor(c.Session), strings.TrimSpace(args.Note))
		return result, nil
	}

	stamped, ok := parseStampedBody(args.Body)
	if !ok {
		return nil, command.Refuse(command.CodeNotStamped, "%s", editRecipe(msg.SeedID))
	}
	if stamped.seedID != msg.SeedID {
		return nil, command.Refuse(command.CodeOtherSeed, "this export belongs to %s, not %s; %s", stamped.seedID, msg.SeedID, editRecipe(msg.SeedID))
	}
	if err := garden.ValidateBodyEdit(stamped.body); err != nil {
		return nil, command.Refuse(command.CodeInvalidBody, "%s", protocol.MentionedText(err))
	}
	if stamped.bodySHA256 != currentStamp {
		return nil, gardenFailure("edit", protocol.Refuse(protocol.RefusalConflict, "%s's body changed before it could be saved; run {attn seed export %s} and reapply your change", seed.ID, msg.SeedID))
	}

	if useBlockDoc {
		baseDoc := seedBackingDoc(currentSB)
		ops, diffErr := attndoc.PlanWholeDocDiff(baseDoc, stamped.body, attndoc.Guard{AllowDelete: args.AllowDelete})
		if diffErr != nil {
			return nil, mapAttnDocCommandError(seed.ID, diffErr)
		}
		nextDoc, committed, applyErr := attndoc.ApplyOps(baseDoc, ops)
		if applyErr != nil {
			return nil, mapAttnDocCommandError(seed.ID, applyErr)
		}
		if err := garden.ValidateBodyEditDoc(nextDoc); err != nil {
			return nil, command.Refuse(command.CodeInvalidBody, "%s", protocol.MentionedText(err))
		}
		exported := attndoc.ExportMarkdown(nextDoc)
		if args.DryRun {
			return d.seedEditPreview(seed, docRow, currentSB, currentStamp, exported, protocol.Ptr(len(committed))), nil
		}
		msg.Body = exported
		msg.Doc = &nextDoc
		msg.BaseBodySHA256 = stamped.bodySHA256
		result, err := d.applySeedBodyEdit(&msg, d.callerActor(c))
		if err != nil {
			var conflict seedBodyConflictError
			if errors.As(err, &conflict) {
				err = protocol.Refuse(protocol.RefusalConflict, "%s; run {attn seed export %s} and reapply your change", protocol.MentionedText(err), msg.SeedID)
			}
			return nil, gardenFailure("edit", err)
		}
		result.OpsApplied = protocol.Ptr(len(committed))
		d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, seedBackingHash(currentSB), committed, nextDoc, d.sessionAuthor(c.Session), strings.TrimSpace(args.Note))
		return result, nil
	}

	if args.DryRun {
		return d.seedEditPreview(seed, docRow, currentSB, currentStamp, stamped.body, nil), nil
	}
	msg.Body, msg.BaseBodySHA256 = stamped.body, stamped.bodySHA256
	result, err := d.applySeedBodyEdit(&msg, d.callerActor(c))
	if err != nil {
		var conflict seedBodyConflictError
		if errors.As(err, &conflict) {
			err = protocol.Refuse(protocol.RefusalConflict, "%s; run {attn seed export %s} and reapply your change", protocol.MentionedText(err), msg.SeedID)
		}
		return nil, gardenFailure("edit", err)
	}
	nextDoc := seedBackingDoc(garden.SeedBody{Body: stamped.body})
	d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, seedBackingHash(currentSB), attndoc.PlanDocDiff(seedBackingDoc(currentSB), nextDoc), nextDoc, d.sessionAuthor(c.Session), strings.TrimSpace(args.Note))
	return result, nil
}

func (d *Daemon) runSeedPatch(_ context.Context, c command.Caller, args command.SeedPatchArgs) (any, error) {
	patches, err := decodeStrictPatchOps(args.Ops)
	if err != nil {
		return nil, err
	}
	msg := seedEditRequest{Cmd: cmdSeedEdit, SeedID: args.Seed, Note: protocol.Ptr(args.Note)}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scoped(&msg, msg.Cmd); err != nil {
		return nil, err
	}
	seed, docRow, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, gardenFailure("patch", err)
	}
	currentSB, err := d.readSeedBodyDoc(seed.ID)
	if err != nil {
		return nil, gardenFailure("patch", err)
	}
	currentStamp := currentSB.SHA256()
	if wantStamp := strings.TrimSpace(args.Stamp); wantStamp != "" && wantStamp != currentStamp {
		return nil, command.Refuse(command.CodeStaleStamp, "seed %s changed (expected stamp %s, current %s)", seed.ID, wantStamp, currentStamp)
	}
	baseDoc := seedBackingDoc(currentSB)
	ops, planErr := attndoc.PlanPatch(baseDoc, patches, attndoc.Guard{AllowDelete: args.AllowDelete})
	if planErr != nil {
		return nil, mapAttnDocCommandError(seed.ID, planErr)
	}
	nextDoc, committed, applyErr := attndoc.ApplyOps(baseDoc, ops)
	if applyErr != nil {
		return nil, mapAttnDocCommandError(seed.ID, applyErr)
	}
	if err := garden.ValidateBodyEditDoc(nextDoc); err != nil {
		return nil, command.Refuse(command.CodeInvalidBody, "%s", protocol.MentionedText(err))
	}
	exported := attndoc.ExportMarkdown(nextDoc)
	if args.DryRun {
		return d.seedEditPreview(seed, docRow, currentSB, currentStamp, exported, protocol.Ptr(len(committed))), nil
	}
	msg.Body = exported
	msg.Doc = &nextDoc
	msg.BaseBodySHA256 = currentStamp
	result, err := d.applySeedBodyEdit(&msg, d.callerActor(c))
	if err != nil {
		var conflict seedBodyConflictError
		if errors.As(err, &conflict) {
			return nil, command.Refuse(command.CodeStaleStamp, "%s", protocol.MentionedText(err))
		}
		return nil, gardenFailure("patch", err)
	}
	result.OpsApplied = protocol.Ptr(len(committed))
	d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, seedBackingHash(currentSB), committed, nextDoc, d.sessionAuthor(c.Session), strings.TrimSpace(args.Note))
	return result, nil
}

func (d *Daemon) runSeedRollback(_ context.Context, c command.Caller, args command.SeedRollbackArgs) (any, error) {
	msg := seedRollbackRequest{Cmd: cmdSeedRollback, SeedID: args.Seed}
	if args.Version != nil {
		msg.Version = protocol.Ptr(int(*args.Version))
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	result, err := d.rollbackSeedBody(&msg, d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("rollback", err)
	}
	return result, nil
}

func (d *Daemon) runSeedAuthorization(_ context.Context, c command.Caller, args command.SeedAuthorizationArgs) (any, error) {
	words := strings.TrimSpace(args.Words)
	if args.Words != "" && words == "" {
		return nil, command.Refuse(command.CodeEmptyWords, "the words are empty; {clear} removes the authorization")
	}
	if words != "" && args.Clear {
		return nil, command.Refuse(command.CodeWordsAndClear, "pass the new words or {clear}, not both")
	}
	msg := protocol.SeedAuthorizationMessage{Cmd: protocol.CmdSeedAuthorization, SeedID: args.Seed, Text: optionalText(words), Clear: optionalTrue(args.Clear)}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	result, err := d.seedAuthorizationRequest(&msg, d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("authorization", err)
	}
	return result, nil
}

type attachArgs struct {
	Seed, Path, Repo, Notebook, URL, Mode, To string
	Reference                                 bool
	Note                                      string
}

func (d *Daemon) runAttachOrDetach(ctx context.Context, c command.Caller, verb string, a attachArgs) (any, error) {
	repo, notebook, url := strings.TrimSpace(a.Repo), strings.TrimSpace(a.Notebook), strings.TrimSpace(a.URL)
	moved, copied := a.Mode == "move", a.Mode == "copy"
	plainManaged := a.Path != "" && repo == "" && notebook == "" && url == "" && !a.Reference
	managed := plainManaged && (verb == "attach" || verb == "detach")
	if managed || moved || copied || a.To != "" {
		return d.commandSeedFileTransfer(ctx, c, verb, a, plainManaged)
	}
	if a.Reference && (a.Path == "" || repo != "" || notebook != "" || url != "") {
		return nil, command.Refuse(command.CodeReferenceNeedsPath, "{reference} removes one old linked {path} without {repo}")
	}
	path := strings.TrimSpace(a.Path)
	var named []string
	for _, flag := range []struct{ name, value string }{{"{notebook}", notebook}, {"{path}", path}, {"{url}", url}} {
		if flag.value != "" {
			named = append(named, flag.name)
		}
	}
	switch len(named) {
	case 0:
		return nil, command.Refuse(command.CodeNoDocument, "name the document: {path} <file> [{repo} <repository>], {notebook} <document-id>, or {url} <url>")
	case 1:
	default:
		return nil, command.Refuse(command.CodeTwoDocuments, "%s were all given and a reference names one document; run it once per document", strings.Join(named, " and "))
	}
	reference := protocol.SeedLinkedDocument{}
	switch {
	case path != "":
		reference.Kind, reference.Path, reference.Repository = "markdown_file", protocol.Ptr(path), optionalText(repo)
	case notebook != "":
		reference.Kind, reference.NotebookDocumentID = "notebook", protocol.Ptr(notebook)
	default:
		reference.Kind, reference.URL = "url", protocol.Ptr(url)
	}
	kind := garden.NoteKindAttach
	if verb == "detach" {
		kind = garden.NoteKindDetach
	}
	return d.noteFor(c, &protocol.SeedNoteMessage{Cmd: protocol.CmdSeedNote, SeedID: a.Seed, Body: a.Note, Kind: protocol.Ptr(string(kind)), Document: &reference})
}

func (d *Daemon) commandSeedFileTransfer(ctx context.Context, c command.Caller, verb string, a attachArgs, plainManaged bool) (any, error) {
	if a.Note != "" {
		return nil, command.Refuse(command.CodeTransferWithNote, "seed file transfers carry their own receipt; {note} applies to log associations")
	}
	msg := protocol.SeedFileTransferMessage{Cmd: protocol.CmdSeedFileTransfer, SeedID: a.Seed}
	if verb == "attach" {
		switch {
		case !plainManaged:
			return nil, command.Refuse(command.CodeTransferNeedsLocalPath, "{mode} applies only to a local {path} without {repo}")
		case a.Mode == "":
			return nil, command.Refuse(command.CodeTransferNeedsMode, "attaching a local {path} needs {mode}")
		}
		msg.Operation, msg.SourcePath = a.Mode, protocol.Ptr(a.Path)
	} else {
		switch {
		case !plainManaged:
			return nil, command.Refuse(command.CodeTransferNeedsManagedPath, "{to} applies only to a managed {path} without {repo}")
		case a.To == "":
			return nil, command.Refuse(command.CodeDetachNeedsTo, "managed detach requires {to} <destination>; use {reference} to remove an old linked path")
		}
		msg.Operation, msg.Filename, msg.DestinationPath = "detach", protocol.Ptr(a.Path), protocol.Ptr(a.To)
	}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scopedFor(c, &msg, msg.Cmd); err != nil {
		return nil, err
	}
	result, err := d.submitSeedFileTransfer(ctx, &msg, d.callerActor(c))
	if err != nil {
		return nil, gardenFailure("file", err)
	}
	return result, nil
}
