package ask

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/document"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
)

const MaxAnswerBytes = 16 << 10

type entryWords func(index int, question protocol.AskQuestion, answer protocol.AskAnswer, files []protocol.Attachment) string

// Reply words the user's answer for the ask's addressee.
func Reply(ask protocol.Ask, client string, answers []protocol.AskAnswer, note string, files []protocol.Attachment, seen []protocol.AskAnswerArtifact, artifactNames map[string]string) (string, error) {
	entry := func(index int, question protocol.AskQuestion, answer protocol.AskAnswer, files []protocol.Attachment) string {
		return prompts.RenderText("ask", "entry", entryValues(index, question, answer, inbox.FileLines(files), artifactNames))
	}
	return reply(ask, answers, note, files, seen, artifactNames, entry, func(entries []string, values prompts.Values) string {
		values["subject"], values["ask_id"], values["entries"] = strconv.Quote(ask.Subject), ask.ID, strings.Join(entries, "\n\n")
		values["client"] = quotedName(client)
		return prompts.RenderText("ask", "answer", values)
	})
}

// ReplyToBot words the user's answer for the bot that asked from its own chat: one line for each question.
func ReplyToBot(ask protocol.Ask, client string, answers []protocol.AskAnswer, note string, files []protocol.Attachment, seen []protocol.AskAnswerArtifact, artifactNames map[string]string) (string, error) {
	return reply(ask, answers, note, files, seen, artifactNames, botLine, func(lines []string, values prompts.Values) string {
		values["lines"] = strings.Join(lines, "\n")
		values["client"] = quotedName(client)
		return prompts.RenderText("ask", "answer-bot", values)
	})
}

func quotedName(client string) string {
	if client == "" {
		return ""
	}
	return strconv.Quote(client)
}

func botLine(_ int, question protocol.AskQuestion, answer protocol.AskAnswer, files []protocol.Attachment) string {
	said := slices.Clone(answer.Picked)
	for _, words := range []*string{answer.Other, answer.Text, answer.Condition} {
		if words != nil && *words != "" {
			said = append(said, *words)
		}
	}
	if len(files) > 0 {
		said = append(said, strings.TrimSpace(inbox.FileLines(files)))
	}
	return prompts.RenderText("ask", "answer-bot-line", prompts.Values{"question": Plain(question.Prompt), "answer": strings.Join(said, ", ")})
}

func reply(ask protocol.Ask, answers []protocol.AskAnswer, note string, files []protocol.Attachment, seen []protocol.AskAnswerArtifact, artifactNames map[string]string, entry entryWords, whole func([]string, prompts.Values) string) (string, error) {
	questions := Questions(ask.Parts)
	byKey, active, err := resolveAnswers(questions, answers)
	if err != nil {
		return "", err
	}
	note = strings.TrimSpace(note)
	if len(byKey) == 0 && note == "" && len(files) == 0 {
		return "", fmt.Errorf("answer at least one question, write a note or attach a file")
	}
	seenLines, err := artifactsSeenLines(seen, artifactNames)
	if err != nil {
		return "", err
	}
	onQuestion, onNote := FilesByQuestion(answers, files)
	entries := make([]string, 0, len(questions))
	visible := 0
	for _, question := range questions {
		if !active[question.Key] {
			continue
		}
		visible++
		entries = append(entries, entry(visible, question, byKey[question.Key], onQuestion[question.Key]))
	}
	text := whole(entries, prompts.Values{
		"note":           blockquote(note),
		"files":          inbox.FileLines(onNote),
		"runs":           runLines(ask.Commands),
		"artifacts_seen": seenLines,
	})
	if len(text) > MaxAnswerBytes {
		return "", fmt.Errorf("an answer holds at most %d KiB", MaxAnswerBytes>>10)
	}
	return text, nil
}

func AwaitsAnswer(parts []protocol.AskPart) bool { return len(Questions(parts)) > 0 }

func Dismissed(ask protocol.Ask) string {
	return prompts.RenderText("ask", "dismissed", prompts.Values{"subject": strconv.Quote(ask.Subject), "ask_id": ask.ID})
}

func Outcome(ask protocol.Ask) (string, error) {
	if ask.Reply != nil && protocol.Deref(ask.Reply.Dismissed) {
		return Dismissed(ask), nil
	}
	return Answered(ask)
}

func Answered(ask protocol.Ask) (string, error) {
	if ask.Reply == nil {
		return "", nil
	}
	questions := Questions(ask.Parts)
	byKey, active, err := resolveAnswers(questions, ask.Reply.Answers)
	if err != nil {
		return "", err
	}
	sections := make([]string, 0, len(questions)+2)
	onQuestion, onNote := FilesByQuestion(ask.Reply.Answers, ask.Reply.Attachments)
	visible := 0
	for _, question := range questions {
		if !active[question.Key] {
			continue
		}
		visible++
		values := answerValues(question, byKey[question.Key], attachedNames(onQuestion[question.Key]))
		answer := prompts.RenderText("ask", "entry-answer", values)
		sections = append(sections, fmt.Sprintf("**%d. %s**\n\n%s", visible, question.Prompt, answer))
	}
	if note := strings.TrimSpace(protocol.Deref(ask.Reply.Note)); note != "" {
		sections = append(sections, blockquote(note))
	}
	if names := attachedNames(onNote); names != "" {
		sections = append(sections, names)
	}
	return strings.Join(sections, "\n\n"), nil
}

// FollowUp words the user's follow-up for the ask's addressee.
func FollowUp(ask protocol.Ask, text string) (string, error) {
	return followUp(text, func(text string) string {
		return prompts.RenderText("ask", "follow-up", prompts.Values{"subject": strconv.Quote(ask.Subject), "ask_id": ask.ID, "text": blockquote(text)})
	})
}

// FollowUpToBot words the user's follow-up for the bot that asked from its own chat.
func FollowUpToBot(subject, text string) (string, error) {
	return followUp(text, func(text string) string {
		return prompts.RenderText("ask", "follow-up-bot", prompts.Values{"subject": Plain(subject), "text": text})
	})
}

func followUp(text string, words func(string) string) (string, error) {
	text = strings.TrimSpace(text)
	if text == "" {
		return "", fmt.Errorf("write the follow-up")
	}
	followUp := words(text)
	if len(followUp) > MaxAnswerBytes {
		return "", fmt.Errorf("a follow-up holds at most %d KiB", MaxAnswerBytes>>10)
	}
	return followUp, nil
}

func questionActive(question protocol.AskQuestion, active map[string]bool, byKey map[string]protocol.AskAnswer) bool {
	if len(question.When) == 0 {
		return true
	}
	for _, cond := range question.When {
		if !whenMatches(cond, active, byKey) {
			return false
		}
	}
	return true
}

func whenMatches(cond protocol.AskWhen, active map[string]bool, byKey map[string]protocol.AskAnswer) bool {
	if !active[cond.Key] {
		return false
	}
	answer, ok := byKey[cond.Key]
	if !ok {
		return false
	}
	if len(answer.Picked) == 0 && strings.TrimSpace(protocol.Deref(answer.Other)) == "" {
		return false
	}
	hit := false
	for _, label := range answer.Picked {
		if strings.EqualFold(label, cond.Value) {
			hit = true
			break
		}
	}
	switch cond.Op {
	case protocol.AskWhenOpEq:
		return hit
	case protocol.AskWhenOpNeq:
		return !hit
	default:
		return false
	}
}

func resolveAnswers(questions []protocol.AskQuestion, answers []protocol.AskAnswer) (map[string]protocol.AskAnswer, map[string]bool, error) {
	rawByKey := make(map[string]protocol.AskAnswer, len(answers))
	for _, answer := range answers {
		if _, ok := questionByKey(questions, answer.Key); !ok {
			return nil, nil, fmt.Errorf("the ask has no question %q", answer.Key)
		}
		if _, dup := rawByKey[answer.Key]; dup {
			return nil, nil, fmt.Errorf("question %s is answered twice", answer.Key)
		}
		rawByKey[answer.Key] = answer
	}
	byKey := make(map[string]protocol.AskAnswer, len(answers))
	active := make(map[string]bool, len(questions))
	for _, question := range questions {
		isActive := questionActive(question, active, byKey)
		active[question.Key] = isActive
		raw, hasRaw := rawByKey[question.Key]
		if !hasRaw {
			continue
		}
		if !isActive {
			if rawHasContent(raw) {
				return nil, nil, fmt.Errorf("question %s is not active", question.Key)
			}
			continue
		}
		normalized, err := normalizeAnswer(question, raw)
		if err != nil {
			return nil, nil, err
		}
		if answered(normalized) {
			byKey[question.Key] = normalized
		}
	}
	return byKey, active, nil
}

func rawHasContent(answer protocol.AskAnswer) bool {
	return len(answer.Picked) > 0 ||
		strings.TrimSpace(protocol.Deref(answer.Other)) != "" ||
		strings.TrimSpace(protocol.Deref(answer.Text)) != "" ||
		strings.TrimSpace(protocol.Deref(answer.Condition)) != "" ||
		len(answer.Attachments) > 0
}

func normalizeAnswer(question protocol.AskQuestion, answer protocol.AskAnswer) (protocol.AskAnswer, error) {
	picked := make([]string, 0, len(answer.Picked))
	for _, label := range answer.Picked {
		canonical, ok := document.ChoiceLabel(question.Choices, label)
		if !ok {
			return answer, fmt.Errorf("question %s has no choice %q", question.Key, label)
		}
		picked = append(picked, canonical)
	}
	answer.Picked = picked
	other := strings.TrimSpace(protocol.Deref(answer.Other))
	text := strings.TrimSpace(protocol.Deref(answer.Text))
	condition := strings.TrimSpace(protocol.Deref(answer.Condition))
	if len(answer.Attachments) > 0 && question.Kind != protocol.AskQuestionKindFile {
		return answer, fmt.Errorf("question %s takes no files", question.Key)
	}
	if condition != "" && len(picked) == 0 {
		return answer, fmt.Errorf("question %s takes a condition only on a pick", question.Key)
	}
	if seen := answer.Artifact; seen != nil && !namesVersion(*seen) {
		return answer, fmt.Errorf("question %s names no artifact version its answer came from", question.Key)
	}
	switch question.Kind {
	case protocol.AskQuestionKindText:
		if len(picked) > 0 || other != "" {
			return answer, fmt.Errorf("question %s takes a written answer", question.Key)
		}
	case protocol.AskQuestionKindNumber:
		if len(picked) > 0 || other != "" {
			return answer, fmt.Errorf("question %s takes a number", question.Key)
		}
		if text != "" {
			val, err := document.ValidateNumberAnswer(question.Number, text)
			if err != nil {
				return answer, fmt.Errorf("question %s %s", question.Key, err.Error())
			}
			text = document.FormatNumber(val)
		}
	case protocol.AskQuestionKindFile:
		if len(picked) > 0 || other != "" || text != "" {
			return answer, fmt.Errorf("question %s takes files", question.Key)
		}
	case protocol.AskQuestionKindOne:
		if text != "" {
			return answer, fmt.Errorf("question %s takes a choice", question.Key)
		}
		if len(picked) > 1 || (len(picked) == 1 && other != "") {
			return answer, fmt.Errorf("question %s takes one choice", question.Key)
		}
	default:
		if text != "" {
			return answer, fmt.Errorf("question %s takes choices", question.Key)
		}
	}
	answer.Other = optional(other)
	answer.Text = optional(text)
	answer.Condition = optional(condition)
	return answer, nil
}

func entryValues(index int, question protocol.AskQuestion, answer protocol.AskAnswer, files string, artifactNames map[string]string) prompts.Values {
	values := answerValues(question, answer, files)
	values["index"] = strconv.Itoa(index)
	values["prompt"] = question.Prompt
	values["artifact"], values["artifact_version"] = "", ""
	if seen := answer.Artifact; seen != nil {
		values["artifact"] = artifactName(*seen, artifactNames)
		values["artifact_version"] = strconv.Itoa(seen.Version)
	}
	return values
}

func namesVersion(seen protocol.AskAnswerArtifact) bool {
	return strings.TrimSpace(seen.ArtifactID) != "" && seen.Version >= 1
}

func artifactName(seen protocol.AskAnswerArtifact, names map[string]string) string {
	if name := names[seen.ArtifactID]; name != "" {
		return name
	}
	return seen.ArtifactID
}

func artifactsSeenLines(seen []protocol.AskAnswerArtifact, names map[string]string) (string, error) {
	lines := make([]string, len(seen))
	for i, artifact := range seen {
		if !namesVersion(artifact) {
			return "", fmt.Errorf("the answer names an artifact the user opened without the version it showed")
		}
		lines[i] = fmt.Sprintf("- %s: version %d", artifactName(artifact, names), artifact.Version)
	}
	return strings.Join(lines, "\n"), nil
}

func answerValues(question protocol.AskQuestion, answer protocol.AskAnswer, files string) prompts.Values {
	picked := pickedLabels(question, answer.Picked)
	text := blockquote(protocol.Deref(answer.Text))
	if question.Kind == protocol.AskQuestionKindNumber {
		picked = protocol.Deref(answer.Text)
		text = ""
	}
	return prompts.Values{
		"question_files": files,
		"picked":         picked,
		"recommended":    strconv.FormatBool(recommendedPick(question, answer)),
		"condition":      protocol.Deref(answer.Condition),
		"other":          protocol.Deref(answer.Other),
		"text":           text,
		"unanswered":     strconv.FormatBool(!answered(answer)),
	}
}

func pickedLabels(question protocol.AskQuestion, picked []string) string {
	if question.Kind != protocol.AskQuestionKindAny {
		return strings.Join(picked, ", ")
	}
	quoted := make([]string, len(picked))
	for i, label := range picked {
		quoted[i] = strconv.Quote(label)
	}
	return strings.Join(quoted, ", ")
}

func recommendedPick(question protocol.AskQuestion, answer protocol.AskAnswer) bool {
	recommended := protocol.Deref(question.Recommended)
	return recommended != "" && len(answer.Picked) == 1 && answer.Other == nil && answer.Picked[0] == recommended
}

func questionByKey(questions []protocol.AskQuestion, key string) (protocol.AskQuestion, bool) {
	for _, question := range questions {
		if question.Key == key {
			return question, true
		}
	}
	return protocol.AskQuestion{}, false
}

func answered(answer protocol.AskAnswer) bool {
	return len(answer.Picked) > 0 || protocol.Deref(answer.Other) != "" || protocol.Deref(answer.Text) != "" || len(answer.Attachments) > 0
}

func FilesByQuestion(answers []protocol.AskAnswer, files []protocol.Attachment) (map[string][]protocol.Attachment, []protocol.Attachment) {
	question := map[string]string{}
	for _, answer := range answers {
		for _, id := range answer.Attachments {
			question[id] = answer.Key
		}
	}
	onQuestion := map[string][]protocol.Attachment{}
	var onNote []protocol.Attachment
	for _, file := range files {
		if key, ok := question[file.ID]; ok {
			onQuestion[key] = append(onQuestion[key], file)
		} else {
			onNote = append(onNote, file)
		}
	}
	return onQuestion, onNote
}

func attachedNames(files []protocol.Attachment) string {
	if len(files) == 0 {
		return ""
	}
	names := make([]string, len(files))
	for i, file := range files {
		names[i] = file.Name
	}
	return "Attached: " + strings.Join(names, ", ")
}

func runLines(commands []protocol.AskCommand) string {
	var lines []string
	for _, command := range commands {
		if len(command.Runs) == 0 {
			lines = append(lines, fmt.Sprintf("- Block %d: not opened in attn.", command.Index))
		}
		for _, run := range command.Runs {
			lines = append(lines, fmt.Sprintf("- Block %d, run %d on %s: %s", command.Index, run.Run, run.Machine, runOutcome(run)))
		}
	}
	return strings.Join(lines, "\n")
}

func runOutcome(run protocol.AskCommandRun) string {
	switch run.State {
	case protocol.AskCommandRunStateEnded:
		return RunStatus(run.ExitCode) + " after " + RunDuration(protocol.Deref(run.DurationMs)) + "."
	case protocol.AskCommandRunStateRefused:
		return "refused, so nothing ran: " + protocol.Deref(run.Why)
	case protocol.AskCommandRunStateRunning:
		return "still running when they answered; attn closes its shell."
	default:
		return "attn did not see it end: " + protocol.Deref(run.Why)
	}
}

func RunStatus(exitCode *int) string {
	if exitCode == nil {
		return "no exit status"
	}
	return "exit " + strconv.Itoa(*exitCode)
}

func RunDuration(ms int) string {
	d := time.Duration(ms) * time.Millisecond
	if d < time.Minute {
		return strconv.FormatFloat(d.Seconds(), 'f', 1, 64) + " s"
	}
	return d.Round(time.Second).String()
}

func blockquote(text string) string {
	if text == "" {
		return ""
	}
	lines := strings.Split(text, "\n")
	for i, line := range lines {
		lines[i] = strings.TrimRight("> "+line, " ")
	}
	return strings.Join(lines, "\n")
}

func optional(text string) *string {
	if text == "" {
		return nil
	}
	return protocol.Ptr(text)
}
