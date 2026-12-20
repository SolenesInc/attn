package sdkparity

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"regexp"
	"slices"
	"sort"
	"strings"
)

// ScrubThreshold sits past the longest identifier in the first corpus: an 88-byte transcript_path
// (hooks/pre-tool-use-then-interrupt, callbacks.jsonl), measured on SDK 0.3.353 and CLI 2.1.353.
const ScrubThreshold = 120

var (
	scrubbedToken = regexp.MustCompile(`^<scrubbed sha256:[0-9a-f]{12} len:\d+>$`)
	proseKeys     = []string{"description", "menuDescription", "argumentHint", "whenToUse", "prompt", "instructions"}
	longProseKeys = []string{"content", "text", "message", "result", "advice", "tool_use_result", "compact_summary"}
	bodyProseKeys = map[string][]string{
		"tools":    {"description"},
		"system":   {"text"},
		"messages": {"text", "thinking", "content"},
	}
	secretHeaders = []string{"authorization", "x-api-key"}
)

func scrubbed(s string) string {
	return scrubbedText(s)
}

func Scrub(r Recording) Recording {
	out := r
	out.Wire = nil
	for _, e := range r.Wire {
		if e.Dir == DirOut && e.Line != nil {
			e.Line = scrubProse(e.Line)
		}
		if e.Dir == DirStderr && e.Raw != nil && len(*e.Raw) > ScrubThreshold {
			raw := scrubbed(*e.Raw)
			e.Raw = &raw
		}
		out.Wire = append(out.Wire, e)
	}
	scrubAll := func(lines []json.RawMessage) []json.RawMessage {
		var mapped []json.RawMessage
		for _, line := range lines {
			mapped = append(mapped, scrubProse(line))
		}
		return mapped
	}
	out.Yielded = scrubAll(r.Yielded)
	out.Callbacks = scrubAll(r.Callbacks)
	out.Calls = scrubAll(r.Calls)
	out.Errors = scrubAll(r.Errors)
	out.API = nil
	for _, line := range r.API {
		v, err := decodeJSON(line)
		if err != nil {
			out.API = append(out.API, line)
			continue
		}
		if summary, ok := v.(map[string]any); ok && summary["body"] != nil {
			summary["body"] = scrubBody(summary["body"])
		}
		out.API = append(out.API, encodeJSON(structural(v)))
	}
	return out
}

func scrubProse(raw json.RawMessage) json.RawMessage {
	v, err := decodeJSON(raw)
	if err != nil {
		return raw
	}
	changed := false
	v = scrubListed(v, false, &changed)
	if !changed {
		return raw
	}
	return encodeJSON(v)
}

func scrubListed(v any, inList bool, changed *bool) any {
	switch v := v.(type) {
	case []any:
		out := make([]any, len(v))
		for i, e := range v {
			out[i] = scrubListed(e, true, changed)
		}
		return out
	case map[string]any:
		out := make(map[string]any, len(v))
		toolResult := v["type"] == "tool_result"
		for k, e := range v {
			if s, ok := e.(string); ok && (inList && (slices.Contains(proseKeys, k) || toolResult && k == "content") || slices.Contains(longProseKeys, k) && len(s) > ScrubThreshold) {
				out[k] = scrubbed(s)
				*changed = *changed || out[k] != s
				continue
			}
			if blocks, ok := e.([]any); ok && toolResult && k == "content" {
				out[k] = scrubKeyed(blocks, []string{"text"})
				*changed = true
				continue
			}
			if blocks, ok := e.([]any); ok && (v["role"] == "user" || v["role"] == "assistant") && k == "content" {
				out[k] = scrubLongText(blocks, changed)
				continue
			}
			if s, ok := e.(string); ok && v["type"] == "system" && k == "text" && len(s) > ScrubThreshold {
				out[k] = scrubbed(s)
				*changed = *changed || out[k] != s
				continue
			}
			if texts, ok := e.([]any); ok && k == "errors" {
				out[k] = scrubLongStrings(texts, changed)
				continue
			}
			out[k] = scrubListed(e, false, changed)
		}
		return out
	}
	return v
}

func scrubLongText(blocks []any, changed *bool) []any {
	out := make([]any, len(blocks))
	for i, b := range blocks {
		block, ok := b.(map[string]any)
		text, isText := block["text"].(string)
		if !ok || !isText || len(text) <= ScrubThreshold {
			out[i] = scrubListed(b, true, changed)
			continue
		}
		scrubbedBlock := make(map[string]any, len(block))
		for k, e := range block {
			scrubbedBlock[k] = e
		}
		scrubbedBlock["text"] = scrubbed(text)
		*changed = true
		out[i] = scrubbedBlock
	}
	return out
}

func scrubLongStrings(texts []any, changed *bool) []any {
	out := make([]any, len(texts))
	for i, e := range texts {
		if s, ok := e.(string); ok && len(s) > ScrubThreshold {
			out[i] = scrubbed(s)
			*changed = true
			continue
		}
		out[i] = scrubListed(e, true, changed)
	}
	return out
}

var (
	maskedHex      = regexp.MustCompile(`\b[0-9a-f]{64}\b`)
	maskedDuration = regexp.MustCompile(`(<\w+_ms>)\d+(</\w+_ms>)`)
	maskedLineMS   = regexp.MustCompile(`(\b\w+_ms: )\d+`)
)

func scrubbedText(s string) string {
	if scrubbedToken.MatchString(s) {
		return s
	}
	s = maskedDuration.ReplaceAllString(s, "${1}<volatile>${2}")
	s = maskedLineMS.ReplaceAllString(s, "${1}<volatile>")
	masked := s
	for _, p := range idPatterns {
		masked = p.pattern.ReplaceAllString(masked, "<"+p.kind+">")
	}
	masked = maskedHex.ReplaceAllString(masked, "<hex64>")
	sum := sha256.Sum256([]byte(masked))
	return fmt.Sprintf("<scrubbed sha256:%s len:%d>", hex.EncodeToString(sum[:])[:12], len(s))
}

const attributionHeader = "x-anthropic-billing-header:"

func scrubBody(v any) any {
	body, ok := v.(map[string]any)
	if !ok {
		return v
	}
	out := make(map[string]any, len(body))
	for k, e := range body {
		if keys, ok := bodyProseKeys[k]; ok {
			out[k] = scrubKeyed(e, keys)
		} else {
			out[k] = e
		}
	}
	if s, ok := body["system"].(string); ok {
		out["system"] = scrubbedText(s)
	}
	return out
}

func scrubKeyed(v any, keys []string) any {
	switch v := v.(type) {
	case []any:
		out := make([]any, len(v))
		for i, e := range v {
			out[i] = scrubKeyed(e, keys)
		}
		return out
	case map[string]any:
		out := make(map[string]any, len(v))
		for k, e := range v {
			if s, ok := e.(string); ok && slices.Contains(keys, k) && !strings.HasPrefix(s, attributionHeader) {
				out[k] = scrubbedText(s)
				continue
			}
			out[k] = scrubKeyed(e, keys)
		}
		return out
	}
	return v
}

func structural(v any) any {
	switch v := v.(type) {
	case string:
		if len(v) > ScrubThreshold {
			return scrubbedText(v)
		}
		return v
	case []any:
		out := make([]any, len(v))
		for i, e := range v {
			out[i] = structural(e)
		}
		return out
	case map[string]any:
		out := make(map[string]any, len(v))
		for k, e := range v {
			out[k] = structural(e)
		}
		return out
	}
	return v
}

func SummarizeRequest(body []byte, header http.Header) json.RawMessage {
	headers := map[string]any{}
	for name, values := range header {
		lower := strings.ToLower(name)
		if slices.Contains(secretHeaders, lower) {
			headers[lower] = SecretPlaceholder
			continue
		}
		var kept []any
		if lower == "anthropic-beta" {
			betas := []any{}
			for _, v := range values {
				for _, beta := range strings.Split(v, ",") {
					betas = append(betas, structural(strings.TrimSpace(beta)))
				}
			}
			headers[lower] = betas
			continue
		}
		for _, v := range values {
			kept = append(kept, structural(v))
		}
		if len(kept) == 1 {
			headers[lower] = kept[0]
		} else {
			headers[lower] = kept
		}
	}
	summary := map[string]any{"headers": headers}
	if v, err := decodeJSON(body); err == nil && len(body) > 0 {
		summary["body"] = structural(scrubBody(v))
	} else if len(body) > 0 {
		summary["body"] = structural(string(body))
	}
	return encodeJSON(summary)
}

type LongString struct {
	File  string
	Path  string
	Value string
}

func LongStrings(r Recording, own []string) []LongString {
	var found []LongString
	var check func(file, at string, raw json.RawMessage)
	check = func(file, at string, raw json.RawMessage) {
		v, err := decodeJSON(raw)
		if err != nil {
			return
		}
		walkPaths(v, at, func(p, s string) {
			if len(s) <= ScrubThreshold || scrubbedToken.MatchString(s) || slices.Contains(own, s) {
				return
			}
			if inner, err := decodeJSON([]byte(s)); err == nil && isContainer(inner) {
				check(file, p+"(json)", json.RawMessage(s))
				return
			}
			found = append(found, LongString{File: file, Path: p, Value: s})
		})
	}
	for i, s := range r.Spawns {
		for j, a := range s.Argv {
			check("spawn.json", fmt.Sprintf("[%d].argv[%d]", i, j), mustJSON(a))
		}
		for j, e := range s.Env {
			check("spawn.json", fmt.Sprintf("[%d].env[%d]", i, j), mustJSON(e))
		}
	}
	for _, e := range r.Wire {
		if e.Line != nil {
			check("wire.jsonl", fmt.Sprintf("#%d.line", e.Seq), e.Line)
		}
		if e.Raw != nil {
			check("wire.jsonl", fmt.Sprintf("#%d.raw", e.Seq), mustJSON(*e.Raw))
		}
	}
	for _, c := range channelFiles {
		for i, line := range *c.get(&r) {
			check(c.name, fmt.Sprintf("#%d", i+1), line)
		}
	}
	return found
}

func isContainer(v any) bool {
	switch v.(type) {
	case map[string]any, []any:
		return true
	}
	return false
}

func mustJSON(v any) json.RawMessage {
	encoded, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	return encoded
}

func walkPaths(v any, at string, visit func(path, s string)) {
	switch v := v.(type) {
	case string:
		visit(at, v)
	case []any:
		for i, e := range v {
			walkPaths(e, fmt.Sprintf("%s[%d]", at, i), visit)
		}
	case map[string]any:
		keys := make([]string, 0, len(v))
		for k := range v {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			visit(at+"{key}", k)
			walkPaths(v[k], at+"."+k, visit)
		}
	}
}
