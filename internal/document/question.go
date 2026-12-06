package document

import (
	"fmt"
	"math"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const MaxChoices = 20

const (
	recommendedPrefix = "Recommended:"
	defaultPrefix     = "Default:"
	defaultAfter      = " after "
	whenPrefix        = "When:"
	minPrefix         = "Min:"
	maxPrefix         = "Max:"
)

var (
	questionKeyPattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z][a-z0-9_-]*$`) })
	numberPattern      = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[+-]?(\d+(\.\d+)?|\.\d+)([eE][+-]?\d+)?$`) })
)

var questionKinds = map[string]protocol.AskQuestionKind{
	":::question":        protocol.AskQuestionKindOne,
	":::question-multi":  protocol.AskQuestionKindAny,
	":::question-text":   protocol.AskQuestionKindText,
	":::question-file":   protocol.AskQuestionKindFile,
	":::question-int":    protocol.AskQuestionKindNumber,
	":::question-number": protocol.AskQuestionKindNumber,
}

func ParseQuestionOpener(opener string) (kind protocol.AskQuestionKind, integer bool, key string, ok bool) {
	head, tail := splitFirstSpace(opener)
	kind, ok = questionKinds[head]
	if !ok {
		return "", false, "", false
	}
	return kind, head == ":::question-int", strings.TrimSpace(tail), true
}

func splitFirstSpace(s string) (head, tail string) {
	if i := strings.IndexAny(s, " \t"); i >= 0 {
		return s[:i], s[i+1:]
	}
	return s, ""
}

func ValidQuestionKey(key string) bool {
	return questionKeyPattern().MatchString(key)
}

func ParseNumber(raw string) (float64, bool) {
	trimmed := strings.TrimSpace(raw)
	if !numberPattern().MatchString(trimmed) {
		return 0, false
	}
	v, err := strconv.ParseFloat(trimmed, 64)
	if err != nil || math.IsNaN(v) || math.IsInf(v, 0) {
		return 0, false
	}
	if v == 0 {
		v = 0
	}
	return v, true
}

func IsWhole(v float64) bool {
	return math.Trunc(v) == v
}

func FormatNumber(v float64) string {
	if v == 0 {
		v = 0
	}
	if math.Abs(v) >= 1e15 || (v != 0 && math.Abs(v) < 1e-6) {
		return strconv.FormatFloat(v, 'g', -1, 64)
	}
	return strconv.FormatFloat(v, 'f', -1, 64)
}

func ValidateNumberAnswer(spec *protocol.AskNumberSpec, raw string) (float64, error) {
	integer := spec != nil && protocol.Deref(spec.Integer)
	v, ok := ParseNumber(raw)
	if !ok {
		if integer {
			return 0, fmt.Errorf("expects a whole number, got %q", strings.TrimSpace(raw))
		}
		return 0, fmt.Errorf("expects a number, got %q", strings.TrimSpace(raw))
	}
	if integer && !IsWhole(v) {
		return 0, fmt.Errorf("expects a whole number, got %s", FormatNumber(v))
	}
	if spec != nil {
		if spec.Min != nil && spec.Max != nil && (v < *spec.Min || v > *spec.Max) {
			return 0, fmt.Errorf("must be between %s and %s, got %s", FormatNumber(*spec.Min), FormatNumber(*spec.Max), FormatNumber(v))
		}
		if spec.Min != nil && v < *spec.Min {
			return 0, fmt.Errorf("must be at least %s, got %s", FormatNumber(*spec.Min), FormatNumber(v))
		}
		if spec.Max != nil && v > *spec.Max {
			return 0, fmt.Errorf("must be at most %s, got %s", FormatNumber(*spec.Max), FormatNumber(v))
		}
	}
	return v, nil
}

type EarlierQuestion struct {
	Line     int
	Question protocol.AskQuestion
}

type QuestionRules struct {
	Strict             bool
	EarlierDefaultLine int
	ValidateWhen       bool
	SelfKey            string
	Earlier            []EarlierQuestion
	LaterKeys          map[string]int
}

type directiveLine struct {
	value  string
	line   int
	offset int
}

func Question(part Block, rules QuestionRules) (protocol.AskQuestion, time.Duration, error) {
	body, firstLineNumber, strict := part.Lines, part.Line+1, rules.Strict
	kind, integer, _, _ := ParseQuestionOpener(part.Opener)
	openerHead, _ := splitFirstSpace(part.Opener)
	question := protocol.AskQuestion{Kind: kind, Choices: []protocol.AskChoice{}}

	inContext := make([]bool, len(body))
	recommended, recommendedLine, recommendedOffset := "", 0, 0
	var fallback directiveLine
	var whenLines []directiveLine
	var minLine, maxLine directiveLine
	var fence Fence

	for offset, line := range body {
		trimmed := strings.TrimSpace(line)
		if fence.Open() {
			fence.Track(line)
			inContext[offset] = true
			continue
		}
		if isDirective(trimmed) {
			return question, 0, strayDirective(trimmed, firstLineNumber+offset)
		}
		choice, isChoice := parseChoice(trimmed)
		recommendation, isRecommendation := strings.CutPrefix(trimmed, recommendedPrefix)
		defaulted, isDefault := strings.CutPrefix(trimmed, defaultPrefix)
		whenText, isWhen := strings.CutPrefix(trimmed, whenPrefix)
		minText, isMin := strings.CutPrefix(trimmed, minPrefix)
		maxText, isMax := strings.CutPrefix(trimmed, maxPrefix)
		if question.Prompt == "" {
			if isChoice || isRecommendation || (strict && (isDefault || isWhen || isMin || isMax)) {
				break
			}
			if trimmed != "" {
				question.Prompt = trimmed
			}
			continue
		}
		if isChoice {
			if len(question.Choices) == MaxChoices {
				return question, 0, &LineError{Line: firstLineNumber + offset, Message: fmt.Sprintf("a question offers at most %d choices", MaxChoices)}
			}
			for _, existing := range question.Choices {
				if strings.EqualFold(existing.Label, choice.Label) {
					return question, 0, &LineError{Line: firstLineNumber + offset, Message: fmt.Sprintf("choice %q appears twice", choice.Label)}
				}
			}
			question.Choices = append(question.Choices, choice)
			continue
		}
		if isRecommendation {
			if recommended != "" {
				return question, 0, &LineError{Line: firstLineNumber + offset, Message: "a question takes one Recommended: line"}
			}
			recommended, recommendedLine, recommendedOffset = strings.TrimSpace(recommendation), firstLineNumber+offset, offset
			continue
		}
		if isDefault {
			if fallback.line != 0 {
				if strict {
					return question, 0, &LineError{Line: firstLineNumber + offset, Message: "a question takes one Default: line"}
				}
				inContext[offset] = true
				continue
			}
			fallback = directiveLine{value: strings.TrimSpace(defaulted), line: firstLineNumber + offset, offset: offset}
			continue
		}
		if isWhen {
			whenLines = append(whenLines, directiveLine{value: strings.TrimSpace(whenText), line: firstLineNumber + offset, offset: offset})
			continue
		}
		if isMin {
			if minLine.line != 0 {
				if strict {
					return question, 0, &LineError{Line: firstLineNumber + offset, Message: "a question takes one Min: line"}
				}
				inContext[offset] = true
				continue
			}
			minLine = directiveLine{value: strings.TrimSpace(minText), line: firstLineNumber + offset, offset: offset}
			continue
		}
		if isMax {
			if maxLine.line != 0 {
				if strict {
					return question, 0, &LineError{Line: firstLineNumber + offset, Message: "a question takes one Max: line"}
				}
				inContext[offset] = true
				continue
			}
			maxLine = directiveLine{value: strings.TrimSpace(maxText), line: firstLineNumber + offset, offset: offset}
			continue
		}
		fence.Track(line)
		inContext[offset] = true
	}

	if question.Prompt == "" {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: "question block has no question"}
	}
	if question.Kind == protocol.AskQuestionKindOne && len(question.Choices) == 0 {
		question.Kind = protocol.AskQuestionKindText
	}
	if question.Kind == protocol.AskQuestionKindText && len(question.Choices) > 0 {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: ":::question-text takes no choices"}
	}
	if strict && question.Kind == protocol.AskQuestionKindFile && len(question.Choices) > 0 {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: ":::question-file takes no choices"}
	}
	if strict && question.Kind == protocol.AskQuestionKindFile && recommended != "" {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: ":::question-file takes no Recommended:"}
	}
	if question.Kind == protocol.AskQuestionKindNumber && len(question.Choices) > 0 {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: fmt.Sprintf("%s takes no choices", openerHead)}
	}
	if question.Kind == protocol.AskQuestionKindAny && len(question.Choices) == 0 {
		return question, 0, &LineError{Line: firstLineNumber - 1, Message: ":::question-multi needs choices"}
	}

	if err := parseNumberBounds(&question, integer, minLine, maxLine, strict, inContext); err != nil {
		return question, 0, err
	}

	if err := parseWhenLines(&question, whenLines, rules, inContext); err != nil {
		return question, 0, err
	}

	if recommended != "" {
		switch question.Kind {
		case protocol.AskQuestionKindText:
			question.Recommended = protocol.Ptr(recommended)
		case protocol.AskQuestionKindNumber:
			val, err := ValidateNumberAnswer(question.Number, recommended)
			switch {
			case err == nil:
				question.Recommended = protocol.Ptr(FormatNumber(val))
			case strict:
				return question, 0, &LineError{Line: recommendedLine, Message: fmt.Sprintf("Recommended: %s", err.Error())}
			default:
				inContext[recommendedOffset] = true
			}
		default:
			label, ok := ChoiceLabel(question.Choices, recommended)
			if !ok {
				return question, 0, &LineError{Line: firstLineNumber - 1, Message: fmt.Sprintf("Recommended: names one choice, and %q is none of them", recommended)}
			}
			question.Recommended = protocol.Ptr(label)
		}
	}

	var after time.Duration
	if fallback.line != 0 {
		var fallen *protocol.AskDefault
		var waits time.Duration
		var err error
		if len(question.When) > 0 {
			err = &LineError{Line: fallback.line, Message: "Default: cannot be used on a conditional question (with When:)"}
		} else {
			fallen, waits, err = parseDefault(question, fallback.value, fallback.line)
			if err == nil && rules.EarlierDefaultLine != 0 {
				err = &LineError{Line: firstLineNumber - 1, Message: fmt.Sprintf("an ask takes one Default:, and the question on line %d already has one", rules.EarlierDefaultLine)}
			}
		}
		switch {
		case err == nil:
			question.Default, after = fallen, waits
		case strict:
			return question, 0, err
		default:
			inContext[fallback.offset] = true
		}
	}

	var context []string
	for offset, keep := range inContext {
		if keep {
			context = append(context, body[offset])
		}
	}
	if text := strings.Trim(strings.Join(context, "\n"), "\n"); strings.TrimSpace(text) != "" {
		question.Context = protocol.Ptr(text)
	}
	return question, after, nil
}

func parseNumberBounds(question *protocol.AskQuestion, integer bool, minLine, maxLine directiveLine, strict bool, inContext []bool) error {
	if question.Kind != protocol.AskQuestionKindNumber {
		for _, item := range []struct {
			name string
			d    directiveLine
		}{{"Min:", minLine}, {"Max:", maxLine}} {
			if item.d.line == 0 {
				continue
			}
			if strict {
				return &LineError{Line: item.d.line, Message: fmt.Sprintf("%s goes in a :::question-int or :::question-number block", item.name)}
			}
			inContext[item.d.offset] = true
		}
		return nil
	}

	var minVal, maxVal *float64
	parseBound := func(name string, d directiveLine) (*float64, error) {
		if d.line == 0 {
			return nil, nil
		}
		v, ok := ParseNumber(d.value)
		if !ok {
			if integer {
				return nil, &LineError{Line: d.line, Message: fmt.Sprintf("%s expects a whole number, got %q", name, d.value)}
			}
			return nil, &LineError{Line: d.line, Message: fmt.Sprintf("%s expects a number, got %q", name, d.value)}
		}
		if integer && !IsWhole(v) {
			return nil, &LineError{Line: d.line, Message: fmt.Sprintf("%s expects a whole number for :::question-int, got %s", name, FormatNumber(v))}
		}
		return protocol.Ptr(v), nil
	}

	var err error
	if minVal, err = parseBound("Min:", minLine); err != nil {
		if strict {
			return err
		}
		inContext[minLine.offset] = true
		minVal = nil
	}
	if maxVal, err = parseBound("Max:", maxLine); err != nil {
		if strict {
			return err
		}
		inContext[maxLine.offset] = true
		maxVal = nil
	}
	if minVal != nil && maxVal != nil && *minVal > *maxVal {
		if strict {
			return &LineError{Line: max(minLine.line, maxLine.line), Message: fmt.Sprintf("Min: (%s) cannot exceed Max: (%s)", FormatNumber(*minVal), FormatNumber(*maxVal))}
		}
		inContext[minLine.offset] = true
		inContext[maxLine.offset] = true
		minVal, maxVal = nil, nil
	}

	var spec protocol.AskNumberSpec
	if integer {
		spec.Integer = protocol.Ptr(true)
	}
	spec.Min, spec.Max = minVal, maxVal
	if spec.Integer != nil || spec.Min != nil || spec.Max != nil {
		question.Number = &spec
	}
	return nil
}

type acceptedWhen struct {
	when protocol.AskWhen
	line int
}

func parseWhenLines(question *protocol.AskQuestion, whenLines []directiveLine, rules QuestionRules, inContext []bool) error {
	if len(whenLines) == 0 {
		return nil
	}
	earlierByKey := make(map[string]EarlierQuestion, len(rules.Earlier))
	var earlierChoiceKeys []string
	for _, eq := range rules.Earlier {
		earlierByKey[eq.Question.Key] = eq
		if eq.Question.Kind == protocol.AskQuestionKindOne || eq.Question.Kind == protocol.AskQuestionKindAny {
			earlierChoiceKeys = append(earlierChoiceKeys, eq.Question.Key)
		}
	}
	var accepted []acceptedWhen
	for _, item := range whenLines {
		cond, err := parseWhenSyntax(item.value, item.line)
		if err == nil && rules.ValidateWhen {
			cond, err = validateWhenTarget(cond, item.line, rules, earlierByKey, earlierChoiceKeys, accepted)
		}
		if err != nil {
			if rules.Strict {
				return err
			}
			inContext[item.offset] = true
			continue
		}
		accepted = append(accepted, acceptedWhen{when: cond, line: item.line})
	}
	if len(accepted) > 0 {
		question.When = make([]protocol.AskWhen, len(accepted))
		for i, a := range accepted {
			question.When[i] = a.when
		}
	}
	return nil
}

func parseWhenSyntax(rest string, lineNumber int) (protocol.AskWhen, error) {
	refuse := func(format string, args ...any) (protocol.AskWhen, error) {
		return protocol.AskWhen{}, &LineError{Line: lineNumber, Message: fmt.Sprintf(format, args...)}
	}
	if rest == "" {
		return refuse(`When: reads "When: <key> = <choice>" or "When: <key> != <choice>"`)
	}
	idx := strings.IndexAny(rest, " \t=!")
	if idx <= 0 {
		return refuse(`When: reads "When: <key> = <choice>" or "When: <key> != <choice>"`)
	}
	key := rest[:idx]
	tail := strings.TrimSpace(rest[idx:])
	var op protocol.AskWhenOp
	var value string
	switch {
	case strings.HasPrefix(tail, "=="):
		wanted := strings.TrimSpace(tail[2:])
		if wanted != "" {
			return refuse(`When: uses "=" not "=="; write "When: %s = %s"`, key, wanted)
		}
		return refuse(`When: uses "=" not "=="; write "When: %s = <choice>"`, key)
	case strings.HasPrefix(tail, "!="):
		op = protocol.AskWhenOpNeq
		value = strings.TrimSpace(tail[2:])
	case strings.HasPrefix(tail, "="):
		op = protocol.AskWhenOpEq
		value = strings.TrimSpace(tail[1:])
	default:
		return refuse(`When: reads "When: <key> = <choice>" or "When: <key> != <choice>"`)
	}
	if !ValidQuestionKey(key) {
		return refuse("When: key %q must start with a lowercase letter and use only lowercase letters, digits, - or _", key)
	}
	if value == "" {
		return refuse(`When: needs a choice value after %q, such as "When: %s %s <choice>"`, whenOpSymbol(op), key, whenOpSymbol(op))
	}
	return protocol.AskWhen{Key: key, Op: op, Value: value}, nil
}

func validateWhenTarget(
	cond protocol.AskWhen,
	lineNumber int,
	rules QuestionRules,
	earlierByKey map[string]EarlierQuestion,
	earlierChoiceKeys []string,
	accepted []acceptedWhen,
) (protocol.AskWhen, error) {
	refuse := func(format string, args ...any) (protocol.AskWhen, error) {
		return protocol.AskWhen{}, &LineError{Line: lineNumber, Message: fmt.Sprintf(format, args...)}
	}
	if cond.Key == rules.SelfKey {
		return refuse("When: cannot reference its own question %q; reference an earlier choice question", cond.Key)
	}
	if laterLine, isLater := rules.LaterKeys[cond.Key]; isLater {
		return refuse("When: %q references the question on line %d, which comes later; move this question after it or reference an earlier choice question", cond.Key, laterLine)
	}
	target, found := earlierByKey[cond.Key]
	if !found {
		if len(earlierChoiceKeys) > 0 {
			return refuse("When: references unknown question %q; earlier choice questions are %s", cond.Key, strings.Join(earlierChoiceKeys, ", "))
		}
		return refuse("When: references unknown question %q, and there are no earlier choice questions", cond.Key)
	}
	if target.Question.Kind != protocol.AskQuestionKindOne && target.Question.Kind != protocol.AskQuestionKindAny {
		return refuse("When: %q targets a %s question, and When: can only check a :::question or :::question-multi choice question", cond.Key, target.Question.Kind)
	}
	canonical, ok := ChoiceLabel(target.Question.Choices, cond.Value)
	if !ok {
		valid := make([]string, len(target.Question.Choices))
		for i, c := range target.Question.Choices {
			valid[i] = strconv.Quote(c.Label)
		}
		return refuse("When: %q has no choice %q; valid choices are %s", cond.Key, cond.Value, strings.Join(valid, ", "))
	}
	cond.Value = canonical
	for _, prev := range accepted {
		if prev.when.Key != cond.Key {
			continue
		}
		if prev.when.Value == cond.Value && prev.when.Op != cond.Op {
			return refuse("When: %s %s %s contradicts When: %s %s %s on line %d",
				cond.Key, whenOpSymbol(cond.Op), cond.Value,
				prev.when.Key, whenOpSymbol(prev.when.Op), prev.when.Value, prev.line)
		}
		if target.Question.Kind == protocol.AskQuestionKindOne &&
			prev.when.Op == protocol.AskWhenOpEq &&
			cond.Op == protocol.AskWhenOpEq &&
			prev.when.Value != cond.Value {
			return refuse("When: %s = %s contradicts When: %s = %s on line %d because %q only allows one choice",
				cond.Key, cond.Value, prev.when.Key, prev.when.Value, prev.line, cond.Key)
		}
	}
	return cond, nil
}

func whenOpSymbol(op protocol.AskWhenOp) string {
	if op == protocol.AskWhenOpNeq {
		return "!="
	}
	return "="
}

func parseDefault(question protocol.AskQuestion, line string, lineNumber int) (*protocol.AskDefault, time.Duration, error) {
	refuse := func(format string, args ...any) (*protocol.AskDefault, time.Duration, error) {
		return nil, 0, &LineError{Line: lineNumber, Message: fmt.Sprintf(format, args...)}
	}
	if question.Kind != protocol.AskQuestionKindOne {
		return refuse("Default: goes in a :::question with choices, where the user picks one")
	}
	cut := strings.LastIndex(line, defaultAfter)
	if cut < 0 {
		return refuse("Default: reads \"Default: <choice> after <duration>\", such as \"Default: %s after 2h\"", question.Choices[0].Label)
	}
	named, duration := strings.TrimSpace(line[:cut]), strings.TrimSpace(line[cut+len(defaultAfter):])
	label, ok := ChoiceLabel(question.Choices, named)
	if !ok {
		return refuse("Default: names one choice, and %q is none of them", named)
	}
	after, err := protocol.ParseDuration(duration)
	if err != nil || after <= 0 {
		return refuse("Default: waits a positive duration such as 30m, 2h or 1d, got %q", duration)
	}
	return &protocol.AskDefault{Choice: label}, after, nil
}

func parseChoice(line string) (protocol.AskChoice, bool) {
	rest, ok := cutCheckbox(line)
	if !ok {
		return protocol.AskChoice{}, false
	}
	label, description := cutWhy(rest)
	label = strings.TrimSpace(label)
	if label == "" {
		return protocol.AskChoice{}, false
	}
	choice := protocol.AskChoice{Label: label}
	if description = strings.TrimSpace(description); description != "" {
		choice.Description = protocol.Ptr(description)
	}
	return choice, true
}

func cutWhy(choice string) (string, string) {
	for _, separator := range []string{" — ", " – ", " -- "} {
		if label, why, found := strings.Cut(choice, separator); found {
			return label, why
		}
	}
	return choice, ""
}

func cutCheckbox(line string) (string, bool) {
	for _, bullet := range []string{"- ", "* "} {
		rest, ok := strings.CutPrefix(line, bullet)
		if !ok {
			continue
		}
		rest = strings.TrimLeft(rest, " ")
		for _, box := range []string{"[ ]", "[x]", "[X]"} {
			if label, ok := strings.CutPrefix(rest, box); ok {
				return label, true
			}
		}
	}
	return "", false
}

func ChoiceLabel(choices []protocol.AskChoice, label string) (string, bool) {
	withoutWhy, _ := cutWhy(label)
	for _, named := range []string{label, withoutWhy} {
		for _, choice := range choices {
			if strings.EqualFold(choice.Label, strings.TrimSpace(named)) {
				return choice.Label, true
			}
		}
	}
	return "", false
}
