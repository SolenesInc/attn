package main

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/harness/builtin"
)

const maxVisionCheckBase64Bytes = 4_500_000

const visionCheckTitle = "attn vision-check"

type visionCheckJSONOutput struct {
	Answer   string  `json:"answer"`
	Model    string  `json:"model"`
	CostUSD  float64 `json:"cost_usd"`
	NumTurns int     `json:"num_turns"`
	IsError  bool    `json:"is_error"`
}

func mediaTypeForPath(path string) (string, error) {
	switch strings.ToLower(filepath.Ext(path)) {
	case ".png":
		return "image/png", nil
	case ".jpg", ".jpeg":
		return "image/jpeg", nil
	case ".gif":
		return "image/gif", nil
	case ".webp":
		return "image/webp", nil
	default:
		return "", fmt.Errorf("unsupported image extension %q (supported: .png, .jpg, .jpeg, .gif, .webp)", filepath.Ext(path))
	}
}

func buildVisionCheckMessage(question, mediaType, base64Data string) (claudesdk.UserMessage, error) {
	msg := map[string]interface{}{
		"type":               "user",
		"parent_tool_use_id": nil,
		"message": map[string]interface{}{
			"role": "user",
			"content": []map[string]interface{}{
				{
					"type": "text",
					"text": question,
				},
				{
					"type": "image",
					"source": map[string]interface{}{
						"type":       "base64",
						"media_type": mediaType,
						"data":       base64Data,
					},
				},
			},
		},
	}
	b, err := json.Marshal(msg)
	return claudesdk.UserMessage{Raw: b}, err
}

func askClaudeAboutImage(ctx context.Context, claudeBin, model string, message claudesdk.UserMessage) (*claudesdk.Result, string, error) {
	var stderr bytes.Buffer
	prompt := make(chan claudesdk.UserMessage, 1)
	prompt <- message
	q, err := query.Start(ctx, query.Params{Prompt: query.Messages(prompt), Options: claudesdk.Options{
		PathToClaudeCodeExecutable: claudesdk.Value(claudeBin),
		Env:                        builtin.ClaudeIdentity(os.Environ()),
		Model:                      claudesdk.Value(model),
		MaxTurns:                   claudesdk.Value(1.0),
		StrictMcpConfig:            claudesdk.Value(true),
		SettingSources:             claudesdk.Value([]string{}),
		Tools:                      claudesdk.Value(claudesdk.ToolNames()),
		Title:                      claudesdk.Value(visionCheckTitle),
		Stderr:                     func(line string) { stderr.WriteString(line) },
	}})
	if err != nil {
		return nil, "", err
	}
	var result *claudesdk.Result
	var runErr error
	for m, err := range q.Messages() {
		if err != nil {
			runErr = err
			continue
		}
		if r, ok := m.Result(); ok && result == nil {
			result = &r
			close(prompt)
		}
	}
	if result == nil {
		close(prompt)
	}
	<-q.Done()
	return result, stderr.String(), runErr
}

func resolveClaudeBinary() (string, error) {
	if p, err := exec.LookPath("claude"); err == nil {
		return p, nil
	}
	home, _ := os.UserHomeDir()
	if home != "" {
		for _, candidate := range []string{
			filepath.Join(home, ".npm-global", "bin", "claude"),
			filepath.Join(home, ".local", "bin", "claude"),
		} {
			if info, err := os.Stat(candidate); err == nil && !info.IsDir() {
				return candidate, nil
			}
		}
	}
	return "", fmt.Errorf("claude CLI not found on PATH, ~/.npm-global/bin, or ~/.local/bin")
}

const visionCheckUsage = "usage: attn vision-check <image> <question> [--model sonnet] [--timeout 120s] [--json]"

func parseVisionCheckArgs(args []string) (image, question, model string, timeout time.Duration, jsonOut bool, err error) {
	fs := flag.NewFlagSet("vision-check", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	modelFlag := fs.String("model", "sonnet", "model to use for the vision check")
	timeoutFlag := fs.Duration("timeout", 120*time.Second, "timeout for the claude CLI call")
	jsonFlag := fs.Bool("json", false, "print a single compact JSON line instead of the bare answer")

	positionals, perr := parseInterspersedFlagArgs(fs, args)
	if perr != nil {
		return "", "", "", 0, false, perr
	}
	if len(positionals) < 2 {
		return "", "", "", 0, false, errors.New(visionCheckUsage)
	}
	if len(positionals) > 2 {
		return "", "", "", 0, false, fmt.Errorf("unexpected extra arguments: %v", positionals[2:])
	}
	return positionals[0], positionals[1], *modelFlag, *timeoutFlag, *jsonFlag, nil
}

func runVisionCheck() {
	imagePath, question, model, timeout, jsonOut, err := parseVisionCheckArgs(os.Args[2:])
	if err != nil {
		fmt.Fprintf(os.Stderr, "vision-check: %v\n", err)
		exit(2)
	}

	mediaType, err := mediaTypeForPath(imagePath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "vision-check: %v\n", err)
		exit(1)
	}

	data, err := os.ReadFile(imagePath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "vision-check: read %s: %v\n", imagePath, err)
		exit(1)
	}
	encoded := base64.StdEncoding.EncodeToString(data)
	if len(encoded) > maxVisionCheckBase64Bytes {
		fmt.Fprintf(os.Stderr, "vision-check: encoded image is %d bytes, over the %d limit; capture with --crop/--max-dim first\n", len(encoded), maxVisionCheckBase64Bytes)
		exit(1)
	}

	message, err := buildVisionCheckMessage(question, mediaType, encoded)
	if err != nil {
		fmt.Fprintf(os.Stderr, "vision-check: build message: %v\n", err)
		exit(1)
	}

	claudeBin, err := resolveClaudeBinary()
	if err != nil {
		fmt.Fprintf(os.Stderr, "vision-check: %v\n", err)
		exit(1)
	}

	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()

	result, stderr, runErr := askClaudeAboutImage(ctx, claudeBin, model, message)
	if result == nil {
		if runErr == nil {
			runErr = errors.New("claude ended without a result")
		}
		fmt.Fprintf(os.Stderr, "vision-check: claude CLI failed: %v\n%s\n", runErr, stderr)
		exit(1)
	}

	if result.IsError || result.Subtype != "success" {
		fmt.Fprintln(os.Stderr, result.Result)
		exit(1)
	}

	if jsonOut {
		out := visionCheckJSONOutput{
			Answer:   result.Result,
			Model:    model,
			CostUSD:  result.TotalCostUSD,
			NumTurns: result.NumTurns,
			IsError:  result.IsError,
		}
		b, err := json.Marshal(out)
		if err != nil {
			fmt.Fprintf(os.Stderr, "vision-check: encode json: %v\n", err)
			exit(1)
		}
		fmt.Println(string(b))
	} else {
		fmt.Println(result.Result)
		fmt.Fprintf(os.Stderr, "vision-check: model=%s cost_usd=%.4f turns=%d\n", model, result.TotalCostUSD, result.NumTurns)
	}
}
