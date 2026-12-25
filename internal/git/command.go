package git

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os"
	"os/exec"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
)

type Operation string

const (
	OpMetadata Operation = "metadata"
	OpStatus   Operation = "status"
	OpDiff     Operation = "diff"
	OpWorktree Operation = "worktree"
	OpNetwork  Operation = "network"
	OpClone    Operation = "clone"
)

type Client struct{}

func NewClient() *Client {
	return &Client{}
}

const slowGitLogThreshold = 2 * time.Second

var (
	logMu sync.RWMutex
	logf  func(format string, args ...interface{})
)

func SetLogFunc(fn func(format string, args ...interface{})) {
	logMu.Lock()
	defer logMu.Unlock()
	logf = fn
}

func defaultTimeout(op Operation) time.Duration {
	switch op {
	case OpStatus, OpMetadata:
		return 2 * time.Minute
	case OpDiff:
		return 10 * time.Minute
	case OpWorktree, OpNetwork:
		return 30 * time.Minute
	case OpClone:
		return 60 * time.Minute
	default:
		return 2 * time.Minute
	}
}

func (c *Client) combinedWithHTTPAuthorization(ctx context.Context, op Operation, dir, authorizationURL, authorization string, args ...string) ([]byte, error) {
	var err error
	authorization, err = authorizationForGitURL(authorizationURL, authorization)
	if err != nil {
		return nil, err
	}
	env := mergedCommandEnv(gitHTTPAuthorizationEnv(authorizationURL, authorization))
	return launchGit(ctx, op, defaultTimeout(op), gitProcess{dir: dir, combined: true, env: env}, args...)
}

func (c *Client) Output(ctx context.Context, op Operation, dir string, args ...string) ([]byte, error) {
	return launchGit(ctx, op, defaultTimeout(op), gitProcess{dir: dir}, args...)
}

var RepositoryEnv = []string{"GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GIT_CEILING_DIRECTORIES", "GIT_DISCOVERY_ACROSS_FILESYSTEM"}

func (c *Client) OutputInRepository(ctx context.Context, op Operation, dir string, repository map[string]string, args ...string) ([]byte, error) {
	return launchGit(ctx, op, defaultTimeout(op), gitProcess{dir: dir, env: repositorySelectedBy(repository)}, args...)
}

func repositorySelectedBy(repository map[string]string) []string {
	env := []string{}
	for _, entry := range os.Environ() {
		if name, _, _ := strings.Cut(entry, "="); !slices.Contains(RepositoryEnv, name) {
			env = append(env, entry)
		}
	}
	for _, name := range RepositoryEnv {
		if value, ok := repository[name]; ok {
			env = append(env, name+"="+value)
		}
	}
	return env
}

func (c *Client) Combined(ctx context.Context, op Operation, dir string, args ...string) ([]byte, error) {
	return launchGit(ctx, op, defaultTimeout(op), gitProcess{dir: dir, combined: true}, args...)
}

func (c *Client) NoOutput(ctx context.Context, op Operation, dir string, args ...string) error {
	_, err := c.Combined(ctx, op, dir, args...)
	return err
}

func (c *Client) OutputWithStdin(ctx context.Context, op Operation, dir string, stdin io.Reader, args ...string) ([]byte, error) {
	return launchGit(ctx, op, defaultTimeout(op), gitProcess{dir: dir, stdin: stdin}, args...)
}

func (c *Client) OutputWithTimeout(ctx context.Context, op Operation, timeout time.Duration, dir string, args ...string) ([]byte, error) {
	return launchGit(ctx, op, timeout, gitProcess{dir: dir}, args...)
}

// How long git's pipes may stay open once git has ended. After 265 calls that ended by themselves they closed within
// 0.72 ms. After 120 kills of clone, fetch and worktree add, what git had started closed them within 4.7 s, on a machine
// with a load of 46.
var pipesHeldLimit = 30 * time.Second

type gitProcess struct {
	dir                 string
	stdin               io.Reader
	combined            bool
	env                 []string
	resolveGitOnEnvPATH bool
	read                func(io.Reader) (enough bool)
}

func readGit(cmd *exec.Cmd, stop context.CancelFunc, read func(io.Reader) bool) error {
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Start(); err != nil {
		return err
	}
	enough := read(stdout)
	if enough {
		stop()
	} else {
		_, _ = io.Copy(io.Discard, stdout)
	}
	err = cmd.Wait()
	if enough {
		return nil
	}
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) {
		exitErr.Stderr = stderr.Bytes()
	}
	return err
}

func launchGit(parent context.Context, op Operation, timeout time.Duration, process gitProcess, args ...string) ([]byte, error) {
	ctx, cancel := context.WithTimeout(parent, timeout)
	defer cancel()

	cmd := exec.CommandContext(ctx, "git", args...)
	if process.resolveGitOnEnvPATH {
		cmd = exec.CommandContext(ctx, "/usr/bin/env", append([]string{"git"}, args...)...)
	}
	cmd.Dir = process.dir
	if process.env != nil {
		cmd.Env = append([]string{}, process.env...)
	}
	if process.stdin != nil {
		cmd.Stdin = process.stdin
	}

	cmd.WaitDelay = pipesHeldLimit

	started := time.Now()
	var out []byte
	var err error
	switch {
	case process.read != nil:
		err = readGit(cmd, cancel, process.read)
	case process.combined:
		out, err = cmd.CombinedOutput()
	default:
		out, err = cmd.Output()
	}
	if errors.Is(err, exec.ErrWaitDelay) {
		err = nil
	}
	logGitCommand(op, process.dir, args, time.Since(started), ctx.Err())

	if cause := context.Cause(parent); cause != nil {
		return out, cause
	}
	if errors.Is(ctx.Err(), context.DeadlineExceeded) {
		return out, describedError{fmt.Sprintf("git %s timed out after %s: git %s", op, timeout, strings.Join(redactGitArgs(args), " ")), context.DeadlineExceeded}
	}
	return out, err
}

type describedError struct {
	message string
	cause   error
}

func (e describedError) Error() string { return e.message }

func (e describedError) Unwrap() error { return e.cause }

func gitHTTPAuthorizationEnv(authorizationURL, authorization string) map[string]string {
	env := map[string]string{"GIT_TERMINAL_PROMPT": "0"}
	if authorization == "" {
		return env
	}
	count, _ := strconv.Atoi(os.Getenv("GIT_CONFIG_COUNT"))
	parsed, _ := url.Parse(authorizationURL)
	scope := "https://" + parsed.Host + "/"
	env["GIT_CONFIG_COUNT"] = strconv.Itoa(count + 1)
	env[fmt.Sprintf("GIT_CONFIG_KEY_%d", count)] = "http." + scope + ".extraHeader"
	env[fmt.Sprintf("GIT_CONFIG_VALUE_%d", count)] = authorization
	return env
}

func mergedCommandEnv(overrides map[string]string) []string {
	values := make(map[string]string, len(os.Environ())+len(overrides))
	for _, entry := range os.Environ() {
		if index := strings.IndexByte(entry, '='); index >= 0 {
			values[entry[:index]] = entry[index+1:]
		}
	}
	for key, value := range overrides {
		values[key] = value
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	out := make([]string, 0, len(keys))
	for _, key := range keys {
		out = append(out, key+"="+values[key])
	}
	return out
}

func logGitCommand(op Operation, dir string, args []string, duration time.Duration, ctxErr error) {
	logMu.RLock()
	fn := logf
	logMu.RUnlock()
	if fn == nil {
		return
	}
	if duration < slowGitLogThreshold && ctxErr == nil {
		return
	}
	status := "slow"
	if errors.Is(ctxErr, context.DeadlineExceeded) {
		status = "timeout"
	}
	fn("git command %s: op=%s duration=%s dir=%s args=%q", status, op, duration.Round(time.Millisecond), dir, redactGitArgs(args))
}

func redactGitArgs(args []string) []string {
	redacted := make([]string, len(args))
	for i, arg := range args {
		redacted[i] = redactGitArg(arg)
	}
	return redacted
}

func redactGitArg(arg string) string {
	parsed, err := url.Parse(arg)
	if err != nil || parsed.Scheme == "" || parsed.Host == "" {
		return arg
	}
	switch parsed.Scheme {
	case "http", "https", "ssh":
	default:
		return arg
	}
	if parsed.User != nil {
		parsed.User = url.User("REDACTED")
	}
	if parsed.RawQuery != "" {
		parsed.RawQuery = "REDACTED"
	}
	if parsed.Fragment != "" {
		parsed.Fragment = "REDACTED"
	}
	return parsed.String()
}
