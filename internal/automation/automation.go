package automation

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/protocol"
	"gopkg.in/yaml.v3"
)

const APIVersion = "attn.dev/automations/v1alpha1"

type DefinitionSpec struct {
	APIVersion string       `yaml:"api_version" json:"api_version"`
	ID         int          `yaml:"id,omitempty" json:"id,omitempty"`
	Name       string       `yaml:"name" json:"name"`
	JoinQueue  *bool        `yaml:"join_queue,omitempty" json:"join_queue,omitempty"`
	Trigger    TriggerSpec  `yaml:"trigger" json:"trigger"`
	Member     string       `yaml:"member,omitempty" json:"member,omitempty"`
	Bot        string       `yaml:"bot,omitempty" json:"bot,omitempty"`
	Prompt     string       `yaml:"prompt" json:"prompt"`
	Launch     LaunchSpec   `yaml:"launch,omitempty" json:"launch,omitzero"`
	Location   LocationSpec `yaml:"location,omitempty" json:"location,omitzero"`
}
type TriggerSpec struct {
	Type         string               `yaml:"type" json:"type"`
	Repositories RepositoryFilterSpec `yaml:"repositories,omitempty" json:"repositories,omitempty"`
	Schedule     *ScheduleSpec        `yaml:"schedule,omitempty" json:"schedule,omitempty"`
	Guard        string               `yaml:"guard,omitempty" json:"guard,omitempty"`
	Continuity   string               `yaml:"continuity,omitempty" json:"continuity,omitempty"`
	CatchUp      string               `yaml:"catch_up,omitempty" json:"catch_up,omitempty"`
}
type ScheduleSpec struct {
	Cron     string `yaml:"cron,omitempty" json:"cron,omitempty"`
	At       string `yaml:"at,omitempty" json:"at,omitempty"`
	TimeZone string `yaml:"time_zone,omitempty" json:"time_zone,omitempty"`
}
type RepositoryFilterSpec struct {
	Mode    string   `yaml:"mode,omitempty" json:"mode,omitempty"`
	Include []string `yaml:"include,omitempty" json:"include,omitempty"`
	Exclude []string `yaml:"exclude,omitempty" json:"exclude,omitempty"`
}
type LaunchSpec struct {
	Driver     string `yaml:"driver" json:"driver"`
	Model      string `yaml:"model,omitempty" json:"model,omitempty"`
	Effort     string `yaml:"effort,omitempty" json:"effort,omitempty"`
	Advisor    string `yaml:"advisor,omitempty" json:"advisor,omitempty"`
	Executable string `yaml:"executable,omitempty" json:"executable,omitempty"`
}
type LocationSpec struct {
	Type              string            `yaml:"type" json:"type"`
	Path              string            `yaml:"path,omitempty" json:"path,omitempty"`
	RepositorySources RepositorySources `yaml:"repository_sources,omitempty" json:"repository_sources,omitempty"`
}
type RepositorySources struct {
	Default   RepositorySource            `yaml:"default" json:"default"`
	Overrides map[string]RepositorySource `yaml:"overrides,omitempty" json:"overrides,omitempty"`
}
type RepositorySource struct {
	Type string `yaml:"type" json:"type"`
	Path string `yaml:"path,omitempty" json:"path,omitempty"`
}
type EffectiveLaunch = launchcontract.UnattendedLaunchSpec
type Snapshot struct {
	APIVersion         string          `json:"api_version"`
	DefinitionRevision int             `json:"definition_revision,omitempty"`
	Prompt             string          `json:"prompt"`
	Member             string          `json:"member,omitempty"`
	Bot                string          `json:"bot,omitempty"`
	Launch             EffectiveLaunch `json:"launch,omitzero"`
	Location           LocationSpec    `json:"location,omitzero"`
	Continuity         string          `json:"continuity"`
	CatchUp            string          `json:"catch_up,omitempty"`
}

var errEnabledManagedOutsideSpec = protocol.Refuse(protocol.RefusalInvalidInput, "enabled is managed outside the spec; use {attn automation enable <id>} or {attn automation disable <id>}")

var errPolicyRemoved = errors.New("policy has been removed; scheduled triggers take continuity and catch_up directly")

func ParseDefinitionYAML(data []byte) (DefinitionSpec, []byte, error) {
	return ParseDefinitionEdit(data, nil)
}

func ParseDefinitionEdit(data []byte, saved func(id int) (DefinitionSpec, bool)) (DefinitionSpec, []byte, error) {
	var spec DefinitionSpec
	var probe map[string]any
	if err := yaml.Unmarshal(data, &probe); err != nil {
		return spec, nil, fmt.Errorf("parse definition: %w", err)
	}
	if _, hasEnabled := probe["enabled"]; hasEnabled {
		return spec, nil, errEnabledManagedOutsideSpec
	}
	if _, hasPolicy := probe["policy"]; hasPolicy {
		return spec, nil, errPolicyRemoved
	}
	dec := yaml.NewDecoder(strings.NewReader(string(data)))
	dec.KnownFields(true)
	if err := dec.Decode(&spec); err != nil {
		return spec, nil, fmt.Errorf("parse definition: %w", err)
	}
	var kept []string
	if saved != nil && spec.ID != 0 {
		if before, found := saved(spec.ID); found {
			kept = before.folders()
		}
	}
	if err := validateDefinition(&spec, kept); err != nil {
		return spec, nil, err
	}
	canonical, err := json.Marshal(spec)
	return spec, canonical, err
}

func (s DefinitionSpec) folders() []string {
	folders := []string{s.Location.Path}
	for _, source := range s.Location.RepositorySources.Overrides {
		folders = append(folders, source.Path)
	}
	return folders
}

func (s DefinitionSpec) RunsInAutomationsQueue() bool {
	return s.JoinQueue != nil && !*s.JoinQueue
}

func MarshalDefinitionYAML(spec DefinitionSpec) ([]byte, error) {
	return yaml.Marshal(spec)
}

var StarterDefinition = DefinitionSpec{
	APIVersion: APIVersion,
	Name:       "My automation",
	JoinQueue:  protocol.Ptr(true),
	Trigger:    TriggerSpec{Type: "manual"},
	Prompt:     "Describe what the agent should do when this automation runs.",
	Launch:     LaunchSpec{},
	Location:   LocationSpec{Type: "directory", Path: "/path/to/repository"},
}

func StarterTemplateYAML() ([]byte, error) {
	return MarshalDefinitionYAML(StarterDefinition)
}

func ValidateDefinition(s *DefinitionSpec) error {
	return validateDefinition(s, nil)
}

func validateDefinition(s *DefinitionSpec, kept []string) error {
	if s == nil {
		return errors.New("definition is required")
	}
	if s.APIVersion != APIVersion {
		return fmt.Errorf("api_version must be %q", APIVersion)
	}
	if s.ID < 0 {
		return errors.New("id must be a positive automation number, or omitted when creating")
	}
	if strings.TrimSpace(s.Name) == "" {
		return errors.New("name is required")
	}
	if s.Trigger.Guard != "" && s.Trigger.Type != "scheduled" {
		return fmt.Errorf("%s trigger cannot configure guard", s.Trigger.Type)
	}
	s.Member, s.Bot = strings.TrimSpace(s.Member), strings.TrimSpace(s.Bot)
	switch s.Trigger.Type {
	case "manual":
		if s.Trigger.Repositories.Mode != "" || len(s.Trigger.Repositories.Include) > 0 || len(s.Trigger.Repositories.Exclude) > 0 {
			return errors.New("manual trigger cannot configure repositories")
		}
		if s.Trigger.Schedule != nil {
			return errors.New("manual trigger cannot configure schedule")
		}
	case "github_review_requested":
		if err := validateRepositoryFilter(&s.Trigger.Repositories); err != nil {
			return err
		}
		if s.Trigger.Schedule != nil {
			return errors.New("github_review_requested trigger cannot configure schedule")
		}
	case "scheduled":
		if s.Trigger.Repositories.Mode != "" || len(s.Trigger.Repositories.Include) > 0 || len(s.Trigger.Repositories.Exclude) > 0 {
			return errors.New("scheduled trigger cannot configure repositories")
		}
		if s.Trigger.Schedule == nil {
			return errors.New("scheduled trigger requires schedule")
		}
		schedule := s.Trigger.Schedule
		if s.Bot != "" && schedule.TimeZone == "" {
			home, err := MachineTimeZone()
			if err != nil {
				return fmt.Errorf("schedule.time_zone is required: %w", err)
			}
			schedule = schedule.OnHomeClock(home)
		}
		if _, err := CompileSchedule(*schedule); err != nil {
			return err
		}
	default:
		return errors.New("trigger.type must be manual, github_review_requested, or scheduled")
	}
	if strings.TrimSpace(s.Prompt) == "" {
		return errors.New("prompt is required")
	}
	if s.Member != "" && s.Bot != "" {
		return errors.New("an automation messages a member or runs as a bot, not both")
	}
	if s.Bot != "" {
		return validateBotTarget(s)
	}
	if s.Member != "" {
		if s.JoinQueue != nil {
			return errors.New("an automation that messages a member starts no session, so it cannot configure join_queue")
		}
		return validateMemberTarget(s)
	}
	if s.JoinQueue == nil {
		s.JoinQueue = protocol.Ptr(true)
	}
	s.Launch.Driver = strings.TrimSpace(strings.ToLower(s.Launch.Driver))
	if s.Launch.Driver == "" {
		return errors.New("launch.driver is required")
	}
	switch s.Location.Type {
	case "directory":
		if err := canonicalizeDirectory(&s.Location.Path, "location.path", kept); err != nil {
			return err
		}
		if s.Location.RepositorySources.Default.Type != "" || len(s.Location.RepositorySources.Overrides) > 0 {
			return errors.New("directory location cannot configure repository_sources")
		}
	case "repository_worktree":
		if strings.TrimSpace(s.Location.Path) != "" {
			return errors.New("repository_worktree location cannot configure path")
		}
		if s.Location.RepositorySources.Default.Type != "managed_cache" {
			return errors.New("repository_sources.default.type must be managed_cache")
		}
		if strings.TrimSpace(s.Location.RepositorySources.Default.Path) != "" {
			return errors.New("managed_cache source cannot configure path")
		}
		canonicalOverrides := make(map[string]RepositorySource, len(s.Location.RepositorySources.Overrides))
		for identity, source := range s.Location.RepositorySources.Overrides {
			parsed, err := git.ParseIdentity(identity)
			canonicalIdentity := parsed.String()
			if err != nil {
				return fmt.Errorf("repository_sources.overrides[%q]: %w", identity, err)
			}
			if source.Type != "local_clone" {
				return fmt.Errorf("repository_sources.overrides[%q].type must be local_clone", identity)
			}
			if err := canonicalizeDirectory(&source.Path, fmt.Sprintf("repository_sources.overrides[%q].path", identity), kept); err != nil {
				return err
			}
			if _, exists := canonicalOverrides[canonicalIdentity]; exists {
				return fmt.Errorf("duplicate repository override %q", canonicalIdentity)
			}
			canonicalOverrides[canonicalIdentity] = source
		}
		s.Location.RepositorySources.Overrides = canonicalOverrides
	default:
		return errors.New("location.type must be directory or repository_worktree")
	}
	switch s.Trigger.Type {
	case "github_review_requested":
		if s.Location.Type != "repository_worktree" {
			return errors.New("github_review_requested trigger requires repository_worktree location")
		}
		if s.Trigger.Continuity != "" {
			return errors.New("github_review_requested trigger does not configure trigger.continuity; it is always per_subject")
		}
		if s.Trigger.CatchUp != "" {
			return errors.New("github_review_requested trigger does not configure trigger.catch_up; it is always latest")
		}
	case "scheduled":
		if s.Location.Type != "directory" {
			return errors.New("scheduled trigger requires directory location")
		}
		if s.Trigger.Continuity == "" {
			s.Trigger.Continuity = "fresh"
		}
		if s.Trigger.Continuity != "fresh" && s.Trigger.Continuity != "singleton" {
			return errors.New("scheduled trigger requires trigger.continuity fresh or singleton")
		}
		if s.Trigger.CatchUp != "skip" && s.Trigger.CatchUp != "latest" {
			return errors.New("scheduled trigger requires trigger.catch_up skip or latest")
		}
	default:
		if s.Trigger.Continuity != "" {
			return errors.New("manual trigger does not configure trigger.continuity; it is always fresh")
		}
		if s.Trigger.CatchUp != "" {
			return errors.New("manual trigger does not configure trigger.catch_up")
		}
	}
	return nil
}

func validateMemberTarget(s *DefinitionSpec) error {
	if s.Trigger.Type != "manual" && s.Trigger.Type != "scheduled" {
		return fmt.Errorf("an automation that messages a member takes a manual or scheduled trigger, not %s", s.Trigger.Type)
	}
	if s.Trigger.Guard != "" {
		return errors.New("an automation that messages a member cannot configure trigger.guard yet")
	}
	if s.Launch != (LaunchSpec{}) {
		return errors.New("an automation that messages a member starts no agent, so it cannot configure launch; the member's own settings apply")
	}
	if !reflect.ValueOf(s.Location).IsZero() {
		return errors.New("an automation that messages a member cannot configure location; the member works in its own folder")
	}
	if s.Trigger.Continuity != "" {
		return errors.New("an automation that messages a member does not configure trigger.continuity; every run goes to the member")
	}
	if s.Trigger.Type == "scheduled" && s.Trigger.CatchUp != "skip" && s.Trigger.CatchUp != "latest" {
		return errors.New("scheduled trigger requires trigger.catch_up skip or latest")
	}
	if s.Trigger.Type == "manual" && s.Trigger.CatchUp != "" {
		return errors.New("manual trigger does not configure trigger.catch_up")
	}
	return nil
}

func validateBotTarget(s *DefinitionSpec) error {
	if s.JoinQueue != nil {
		return errors.New("an automation that runs as a bot answers in the bot's chat, so it cannot configure join_queue")
	}
	if s.Trigger.Type != "scheduled" {
		return fmt.Errorf("an automation that runs as a bot takes a scheduled trigger, not %s", s.Trigger.Type)
	}
	if s.Trigger.Guard != "" {
		return errors.New("an automation that runs as a bot cannot configure trigger.guard")
	}
	if s.Launch != (LaunchSpec{}) {
		return errors.New("an automation that runs as a bot cannot configure launch; the bot chat's harness, model and effort apply")
	}
	if !reflect.ValueOf(s.Location).IsZero() {
		return errors.New("an automation that runs as a bot cannot configure location; the bot works in its bot folder")
	}
	if s.Trigger.Continuity != "" {
		return errors.New("an automation that runs as a bot does not configure trigger.continuity; every run goes to its routine chat")
	}
	if s.Trigger.CatchUp == "" {
		s.Trigger.CatchUp = "latest"
	}
	if s.Trigger.CatchUp != "skip" && s.Trigger.CatchUp != "latest" {
		return errors.New("scheduled trigger requires trigger.catch_up skip or latest")
	}
	return nil
}

func (s DefinitionSpec) StartsAgent() bool { return s.Member == "" && s.Bot == "" }

func (s Snapshot) StartsAgent() bool { return s.Member == "" && s.Bot == "" }

func ResolvedTriggerPolicy(spec DefinitionSpec) (string, string) {
	switch spec.Trigger.Type {
	case "github_review_requested":
		return "per_subject", "latest"
	case "scheduled":
		continuity := spec.Trigger.Continuity
		if continuity == "" {
			continuity = "fresh"
		}
		return continuity, spec.Trigger.CatchUp
	default:
		return "fresh", ""
	}
}

func validateRepositoryFilter(filter *RepositoryFilterSpec) error {
	if filter.Mode == "" {
		filter.Mode = "all_accessible"
	}
	if filter.Mode != "all_accessible" {
		return errors.New("trigger.repositories.mode must be all_accessible")
	}
	canonicalize := func(field string, values []string) ([]string, error) {
		seen := make(map[string]bool, len(values))
		out := make([]string, 0, len(values))
		for _, value := range values {
			parsed, err := git.ParseIdentity(value)
			if err != nil {
				return nil, fmt.Errorf("trigger.repositories.%s entry %q: %w", field, value, err)
			}
			identity := parsed.String()
			if seen[identity] {
				return nil, fmt.Errorf("duplicate trigger.repositories.%s entry %q", field, identity)
			}
			seen[identity] = true
			out = append(out, identity)
		}
		return out, nil
	}
	var err error
	if filter.Include, err = canonicalize("include", filter.Include); err != nil {
		return err
	}
	if filter.Exclude, err = canonicalize("exclude", filter.Exclude); err != nil {
		return err
	}
	excluded := make(map[string]bool, len(filter.Exclude))
	for _, identity := range filter.Exclude {
		excluded[identity] = true
	}
	for _, identity := range filter.Include {
		if excluded[identity] {
			return fmt.Errorf("repository %q cannot be both included and excluded", identity)
		}
	}
	return nil
}

func (filter RepositoryFilterSpec) Matches(identity string) bool {
	parsed, err := git.ParseIdentity(identity)
	if err != nil {
		return false
	}
	canonical := parsed.String()
	for _, excluded := range filter.Exclude {
		if excluded == canonical {
			return false
		}
	}
	if len(filter.Include) == 0 {
		return true
	}
	for _, included := range filter.Include {
		if included == canonical {
			return true
		}
	}
	return false
}

func canonicalizeDirectory(path *string, field string, kept []string) error {
	if path == nil || !filepath.IsAbs(*path) {
		return fmt.Errorf("%s must be absolute", field)
	}
	if slices.Contains(kept, *path) {
		return nil
	}
	info, err := os.Stat(*path)
	if err != nil {
		return fmt.Errorf("%s: %w", field, err)
	}
	if !info.IsDir() {
		return fmt.Errorf("%s must be a directory", field)
	}
	canonicalPath, err := filepath.EvalSymlinks(*path)
	if err != nil {
		return fmt.Errorf("canonicalize %s: %w", field, err)
	}
	*path = filepath.Clean(canonicalPath)
	return nil
}

type PullRequestInput struct {
	Provider       string `json:"provider"`
	Host           string `json:"host"`
	Owner          string `json:"owner"`
	Repository     string `json:"repository"`
	Number         int    `json:"number"`
	URL            string `json:"url"`
	Title          string `json:"title,omitempty"`
	Body           string `json:"body,omitempty"`
	Author         string `json:"author,omitempty"`
	Draft          bool   `json:"draft"`
	State          string `json:"state"`
	HeadSHA        string `json:"head_sha"`
	HeadRef        string `json:"head_ref,omitempty"`
	HeadRepository string `json:"head_repository,omitempty"`
	BaseSHA        string `json:"base_sha,omitempty"`
	BaseRef        string `json:"base_ref,omitempty"`
}

func ParsePullRequestInput(raw json.RawMessage) (PullRequestInput, error) {
	var input PullRequestInput
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&input); err != nil {
		return input, fmt.Errorf("parse pull request input: %w", err)
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return input, errors.New("parse pull request input: expected one JSON object")
	}
	if input.Provider != "github" {
		return input, errors.New("pull request input provider must be github")
	}
	identity, err := git.ParseIdentity(input.Host + "/" + input.Owner + "/" + input.Repository)
	if err != nil {
		return input, fmt.Errorf("pull request repository: %w", err)
	}
	input.Host, input.Owner, input.Repository = identity.Host, identity.Owner, identity.Name
	if input.Number <= 0 {
		return input, errors.New("pull request number must be positive")
	}
	if strings.TrimSpace(input.URL) == "" {
		return input, errors.New("pull request url is required")
	}
	urlHost, urlOwner, urlRepository, urlNumber, err := ParsePullRequestURL(input.URL)
	if err != nil {
		return input, err
	}
	if urlHost != input.Host || urlOwner != input.Owner || urlRepository != input.Repository || urlNumber != input.Number {
		return input, errors.New("pull request url does not match repository identity and number")
	}
	if matched, _ := regexp.MatchString(`^[0-9a-fA-F]{40}$`, input.HeadSHA); !matched {
		return input, errors.New("pull request head_sha must be a full commit SHA")
	}
	input.HeadSHA = strings.ToLower(input.HeadSHA)
	return input, nil
}

func (input PullRequestInput) RepositoryIdentity() string {
	return input.Host + "/" + input.Owner + "/" + input.Repository
}

func (input PullRequestInput) SubjectKey() string {
	return input.RepositoryIdentity() + "#" + strconv.Itoa(input.Number)
}

func ParsePullRequestURL(raw string) (host, owner, repository string, number int, err error) {
	parsed, err := url.Parse(strings.TrimSpace(raw))
	if err != nil {
		return "", "", "", 0, fmt.Errorf("parse pull request url: %w", err)
	}
	if parsed.Scheme != "https" || parsed.User != nil || parsed.RawQuery != "" || parsed.Fragment != "" || parsed.Hostname() == "" || parsed.Port() != "" {
		return "", "", "", 0, errors.New("pull request url must be an https repository pull URL")
	}
	parts := strings.Split(strings.Trim(strings.TrimSpace(parsed.EscapedPath()), "/"), "/")
	if len(parts) != 4 || parts[2] != "pull" {
		return "", "", "", 0, errors.New("pull request url path must be /owner/repository/pull/number")
	}
	for i := range parts {
		decoded, decodeErr := url.PathUnescape(parts[i])
		if decodeErr != nil || decoded != parts[i] || strings.TrimSpace(decoded) == "" {
			return "", "", "", 0, errors.New("pull request url contains an invalid path component")
		}
	}
	number, err = strconv.Atoi(parts[3])
	if err != nil || number <= 0 {
		return "", "", "", 0, errors.New("pull request url number must be positive")
	}
	identity, err := git.ParseIdentity(parsed.Hostname() + "/" + parts[0] + "/" + parts[1])
	if err != nil {
		return "", "", "", 0, err
	}
	return identity.Host, identity.Owner, identity.Name, number, nil
}

func Effective(spec DefinitionSpec, revision int) (Snapshot, error) {
	continuity, catchUp := ResolvedTriggerPolicy(spec)
	if !spec.StartsAgent() {
		return Snapshot{APIVersion: APIVersion, DefinitionRevision: revision, Prompt: spec.Prompt, Member: spec.Member, Bot: spec.Bot, Continuity: continuity, CatchUp: catchUp}, nil
	}
	launch := EffectiveLaunch{
		Agent:               spec.Launch.Driver,
		Model:               spec.Launch.Model,
		Effort:              spec.Launch.Effort,
		Advisor:             spec.Launch.Advisor,
		Executable:          spec.Launch.Executable,
		ApprovalProductMode: launchcontract.ApprovalAuto,
		ApprovalDriverMode:  launchcontract.ApprovalAuto,
		DirectoryTrust:      launchcontract.TrustConfiguredDirectory,
		Recovery:            launchcontract.RecoveryAdoptOrRestartFresh,
	}
	if err := launch.Validate(); err != nil {
		return Snapshot{}, err
	}
	return Snapshot{APIVersion: APIVersion, DefinitionRevision: revision, Prompt: spec.Prompt, Launch: launch, Location: spec.Location, Continuity: continuity, CatchUp: catchUp}, nil
}

func (s Snapshot) OnDemand() Snapshot {
	s.Continuity, s.CatchUp = "fresh", ""
	return s
}

type ContinuationContract struct {
	Prompt   string
	Launch   EffectiveLaunch
	Location LocationSpec
}

func NewContinuationContract(prompt string, launch EffectiveLaunch, location LocationSpec) ContinuationContract {
	return ContinuationContract{Prompt: prompt, Launch: launch, Location: location}
}

func (s Snapshot) ContinuationContract() ContinuationContract {
	return NewContinuationContract(s.Prompt, s.Launch, s.Location)
}

func normalizedLaunch(launch EffectiveLaunch) EffectiveLaunch {
	if launch.ApprovalDriverMode == launchcontract.ApprovalAutoReview {
		launch.ApprovalDriverMode = launchcontract.ApprovalAuto
	}
	return launch
}

func (c ContinuationContract) Equal(other ContinuationContract) bool {
	if c.Prompt != other.Prompt || normalizedLaunch(c.Launch) != normalizedLaunch(other.Launch) {
		return false
	}
	leftJSON, leftErr := json.Marshal(c.Location)
	rightJSON, rightErr := json.Marshal(other.Location)
	return leftErr == nil && rightErr == nil && string(leftJSON) == string(rightJSON)
}

type DeliveryIDs struct {
	SeedID    string
	SessionID protocol.SessionID
	ProfileID string
}
type WorkRequest struct {
	RunID, SubjectKey, ContinuityKey, Provider string
	DefinitionID                               int
	Prompt, Member, Bot                        string
	Context                                    json.RawMessage
	Launch                                     EffectiveLaunch
	Location                                   LocationSpec
	IDs                                        DeliveryIDs
}
type PreparedLocation struct {
	Directory string          `json:"directory"`
	Revision  string          `json:"revision,omitempty"`
	Resolved  json.RawMessage `json:"resolved"`
}
type ResolvedLocation struct {
	Type             string           `json:"type"`
	Path             string           `json:"path,omitempty"`
	Repository       string           `json:"repository,omitempty"`
	ConfiguredSource RepositorySource `json:"configured_source,omitempty"`
	MainRepository   string           `json:"main_repository,omitempty"`
	Worktree         string           `json:"worktree,omitempty"`
	Revision         string           `json:"revision,omitempty"`
	ProviderRef      string           `json:"provider_ref,omitempty"`
}
type DeliveryResult struct {
	SeedID    string
	SessionID protocol.SessionID
	ProfileID string
	Directory string
	Revision  string
	Mode      string
	Resolved  json.RawMessage
}
type Deliverer interface {
	Deliver(context.Context, WorkRequest) (DeliveryResult, error)
}
