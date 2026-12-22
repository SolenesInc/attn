package github

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"golang.org/x/time/rate"
)

func GitHTTPSAuthorizationHeader(token string) string {
	if token == "" {
		return ""
	}
	return "Basic " + base64.StdEncoding.EncodeToString([]byte("x-access-token:"+token))
}

func (c *Client) GitHTTPSAuthorizationHeader() string {
	if c == nil {
		return ""
	}
	return GitHTTPSAuthorizationHeader(c.token)
}

var ErrRateLimited = errors.New("GitHub rate limit exceeded")

var ErrNoToken = errors.New("no GitHub token available")

var ErrNotFound = errors.New("GitHub cannot find it")

const BudgetTimer stepclock.Name = "github-budget"

type APIError struct {
	StatusCode int
	Body       string
}

func (e *APIError) Error() string {
	return fmt.Sprintf("GitHub API error %d: %s", e.StatusCode, e.Body)
}

var ErrStopping = errors.New("attn is stopping, so this GitHub request was not sent")

type RateLimitInfo struct {
	Resource  string
	Remaining int
	ResetAt   time.Time
}

type Client struct {
	host       string
	baseURL    string
	token      string
	httpClient *http.Client

	rateLimitsMu sync.RWMutex
	rateLimits   map[string]*RateLimitInfo
	spend        map[string]*spendWindow
	logf         func(format string, args ...any)

	selfLimiter *rate.Limiter
	stopPacing  context.Context

	responsesMu sync.Mutex
	responses   map[string]*cachedResponse
}

const cachedResponseUnusedFor = time.Hour

type cachedResponse struct {
	etag     string
	body     []byte
	lastUsed time.Time
}

func newClientWithToken(stopPacing context.Context, logf func(format string, args ...any), host, baseURL, token string) (*Client, error) {
	if token == "" {
		return nil, ErrNoToken
	}
	if token == "test-token" && baseURL == "https://api.github.com" {
		return nil, fmt.Errorf("refusing to use real GitHub API with test token - use a mock server URL")
	}

	return &Client{
		host:    host,
		baseURL: baseURL,
		token:   token,
		httpClient: &http.Client{
			Timeout:   30 * time.Second,
			Transport: mockGatewayTransport(),
		},
		rateLimits:  make(map[string]*RateLimitInfo),
		spend:       make(map[string]*spendWindow),
		logf:        logf,
		selfLimiter: rate.NewLimiter(rate.Limit(1), 60),
		stopPacing:  stopPacing,
		responses:   make(map[string]*cachedResponse),
	}, nil
}

func (c *Client) IsAvailable() bool {
	return c.token != ""
}

func (c *Client) doRequest(method, path string, body interface{}) ([]byte, error) {
	return c.doRequestContext(context.Background(), method, path, body)
}

func (c *Client) doRequestContext(ctx context.Context, method, path string, body interface{}) ([]byte, error) {
	return c.doRequestWithClient(ctx, c.httpClient, method, path, body)
}

func (c *Client) doRequestWithClient(ctx context.Context, httpClient *http.Client, method, path string, body interface{}) ([]byte, error) {
	respBody, _, err := c.send(ctx, httpClient, method, path, body, nil)
	return respBody, err
}

func (c *Client) conditionalGet(ctx context.Context, path string) ([]byte, error) {
	c.responsesMu.Lock()
	cached := c.responses[path]
	c.responsesMu.Unlock()

	header := http.Header{}
	if cached != nil {
		header.Set("If-None-Match", cached.etag)
	}
	body, resp, err := c.send(ctx, c.httpClient, "GET", path, nil, header)
	if err != nil {
		return nil, err
	}

	now := stepclock.Process().Wall()
	c.responsesMu.Lock()
	defer c.responsesMu.Unlock()
	switch etag := resp.Header.Get("ETag"); {
	case resp.StatusCode == http.StatusNotModified:
		body = cached.body
		c.responses[path] = &cachedResponse{etag: cached.etag, body: cached.body, lastUsed: now}
	case etag != "":
		c.responses[path] = &cachedResponse{etag: etag, body: body, lastUsed: now}
	default:
		delete(c.responses, path)
	}
	for kept, entry := range c.responses {
		if now.Sub(entry.lastUsed) > cachedResponseUnusedFor {
			delete(c.responses, kept)
		}
	}
	return body, nil
}

func (c *Client) send(ctx context.Context, httpClient *http.Client, method, path string, body interface{}, header http.Header) ([]byte, *http.Response, error) {
	if err := c.awaitBudget(ctx); err != nil {
		return nil, nil, err
	}

	requestURL := path
	parsedURL, err := url.Parse(path)
	if err != nil || !parsedURL.IsAbs() {
		requestURL = c.baseURL + path
	}

	var bodyReader io.Reader
	if body != nil {
		jsonBody, err := json.Marshal(body)
		if err != nil {
			return nil, nil, fmt.Errorf("marshal body: %w", err)
		}
		bodyReader = bytes.NewReader(jsonBody)
	}

	req, err := http.NewRequestWithContext(ctx, method, requestURL, bodyReader)
	if err != nil {
		return nil, nil, fmt.Errorf("create request: %w", err)
	}

	req.Header.Set("Authorization", "Bearer "+c.token)
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("X-GitHub-Api-Version", "2022-11-28")
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	for name, values := range header {
		req.Header[name] = values
	}

	resp, err := httpClient.Do(req)
	if err != nil {
		if cause := context.Cause(ctx); cause != nil {
			return nil, nil, cause
		}
		return nil, nil, fmt.Errorf("request failed: %w", err)
	}
	defer resp.Body.Close()

	c.recordResponse(req.URL.Path, resp)

	respBody, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, nil, fmt.Errorf("read response: %w", err)
	}

	if resp.StatusCode == 403 || resp.StatusCode == 429 {
		if remaining := resp.Header.Get("X-RateLimit-Remaining"); remaining == "0" {
			return nil, nil, fmt.Errorf("%w: %s", ErrRateLimited, string(respBody))
		}
	}

	if resp.StatusCode >= 400 {
		return nil, nil, &APIError{StatusCode: resp.StatusCode, Body: string(respBody)}
	}

	return respBody, resp, nil
}

func (c *Client) awaitBudget(ctx context.Context) error {
	clock := stepclock.Process()
	now := clock.Now()
	reservation := c.selfLimiter.ReserveN(now, 1)
	delay := reservation.DelayFrom(now)
	if delay == 0 {
		return nil
	}
	budget := clock.NewTimer(BudgetTimer, delay)
	defer budget.Stop()
	select {
	case <-budget.C():
		return nil
	case <-c.stopPacing.Done():
		reservation.CancelAt(clock.Now())
		return ErrStopping
	case <-ctx.Done():
		reservation.CancelAt(clock.Now())
		return fmt.Errorf("waiting for attn's budget of %v GitHub requests per second, burst %d: %w", c.selfLimiter.Limit(), c.selfLimiter.Burst(), context.Cause(ctx))
	}
}

func (c *Client) recordResponse(requestPath string, resp *http.Response) {
	resource := resp.Header.Get("X-RateLimit-Resource")
	if resource == "" {
		resource = "core"
	}
	remaining, remainingErr := strconv.Atoi(resp.Header.Get("X-RateLimit-Remaining"))
	resetUnix, resetErr := strconv.ParseInt(resp.Header.Get("X-RateLimit-Reset"), 10, 64)
	used, usedErr := strconv.Atoi(resp.Header.Get("X-RateLimit-Used"))

	c.rateLimitsMu.Lock()
	if remainingErr == nil && resetErr == nil {
		c.rateLimits[resource] = &RateLimitInfo{
			Resource:  resource,
			Remaining: remaining,
			ResetAt:   time.Unix(resetUnix, 0),
		}
	}
	window := c.spend[resource]
	closedLine := ""
	if window == nil {
		window = newSpendWindow()
		c.spend[resource] = window
	}
	if resetErr == nil && resetUnix > window.reset {
		if window.reset != 0 {
			closedLine = window.line(c.host, resource)
			window = newSpendWindow()
			c.spend[resource] = window
		}
		window.reset = resetUnix
	}
	if usedErr == nil {
		window.accountUsed = used
	}
	window.count(spendEndpointOf(requestPath), spendStatusOf(resp.StatusCode))
	c.rateLimitsMu.Unlock()

	if closedLine != "" {
		c.logf("%s", closedLine)
	}
}

func (c *Client) IsRateLimited(resource string) (bool, time.Time) {
	c.rateLimitsMu.RLock()
	defer c.rateLimitsMu.RUnlock()

	info, ok := c.rateLimits[resource]
	if !ok {
		return false, time.Time{}
	}

	if info.Remaining < 5 && stepclock.Process().Wall().Before(info.ResetAt) {
		return true, info.ResetAt
	}

	return false, time.Time{}
}

func (c *Client) GetRateLimit(resource string) *RateLimitInfo {
	c.rateLimitsMu.RLock()
	defer c.rateLimitsMu.RUnlock()

	if info, ok := c.rateLimits[resource]; ok {
		return &RateLimitInfo{
			Resource:  info.Resource,
			Remaining: info.Remaining,
			ResetAt:   info.ResetAt,
		}
	}
	return nil
}

type searchResult struct {
	TotalCount int          `json:"total_count"`
	Items      []searchItem `json:"items"`
}

type searchItem struct {
	Number        int    `json:"number"`
	Title         string `json:"title"`
	HTMLURL       string `json:"html_url"`
	Draft         bool   `json:"draft"`
	RepositoryURL string `json:"repository_url"`
	Comments      int    `json:"comments"`
	User          *struct {
		Login string `json:"login"`
	} `json:"user"`
	PullRequest *struct {
		URL string `json:"url"`
	} `json:"pull_request"`
}

func extractRepoFromURL(repoURL string) string {
	re := regexp.MustCompile(`/repos/([^/]+/[^/]+)$`)
	matches := re.FindStringSubmatch(repoURL)
	if len(matches) == 2 {
		return matches[1]
	}
	return ""
}

func (c *Client) SearchAuthoredPRs() ([]*protocol.PR, error) {
	query := url.QueryEscape("is:pr is:open author:@me")
	path := fmt.Sprintf("/search/issues?q=%s&per_page=50", query)

	body, err := c.doRequest("GET", path, nil)
	if err != nil {
		return nil, err
	}

	var result searchResult
	if err := json.Unmarshal(body, &result); err != nil {
		return nil, fmt.Errorf("parse response: %w", err)
	}

	var prs []*protocol.PR
	for _, item := range result.Items {
		if item.Draft {
			continue
		}

		repo := extractRepoFromURL(item.RepositoryURL)
		author := ""
		if item.User != nil {
			author = item.User.Login
		}
		prs = append(prs, &protocol.PR{
			ID:           protocol.FormatPRID(c.host, repo, item.Number),
			Host:         c.host,
			Repo:         repo,
			Number:       item.Number,
			Title:        item.Title,
			URL:          item.HTMLURL,
			Author:       author,
			Role:         protocol.PRRoleAuthor,
			State:        protocol.PRStateWaiting,
			Reason:       "",
			CommentCount: protocol.Ptr(item.Comments),
		})
	}

	return prs, nil
}

func (c *Client) SearchReviewRequestedPRs() ([]*protocol.PR, error) {
	query := url.QueryEscape("is:pr is:open review-requested:@me")
	path := fmt.Sprintf("/search/issues?q=%s&per_page=50", query)

	body, err := c.doRequest("GET", path, nil)
	if err != nil {
		return nil, err
	}

	var result searchResult
	if err := json.Unmarshal(body, &result); err != nil {
		return nil, fmt.Errorf("parse response: %w", err)
	}

	var prs []*protocol.PR
	for _, item := range result.Items {
		if item.Draft {
			continue
		}

		repo := extractRepoFromURL(item.RepositoryURL)
		author := ""
		if item.User != nil {
			author = item.User.Login
		}
		prs = append(prs, &protocol.PR{
			ID:           protocol.FormatPRID(c.host, repo, item.Number),
			Host:         c.host,
			Repo:         repo,
			Number:       item.Number,
			Title:        item.Title,
			URL:          item.HTMLURL,
			Author:       author,
			Role:         protocol.PRRoleReviewer,
			State:        protocol.PRStateWaiting,
			Reason:       protocol.PRReasonReviewNeeded,
			CommentCount: protocol.Ptr(item.Comments),
		})
	}

	return prs, nil
}

func (c *Client) SearchReviewedByMePRs() ([]*protocol.PR, error) {
	query := url.QueryEscape("is:pr is:open reviewed-by:@me")
	path := fmt.Sprintf("/search/issues?q=%s&per_page=50", query)

	body, err := c.doRequest("GET", path, nil)
	if err != nil {
		return nil, err
	}

	var result searchResult
	if err := json.Unmarshal(body, &result); err != nil {
		return nil, fmt.Errorf("parse response: %w", err)
	}

	var prs []*protocol.PR
	for _, item := range result.Items {
		if item.Draft {
			continue
		}

		repo := extractRepoFromURL(item.RepositoryURL)
		author := ""
		if item.User != nil {
			author = item.User.Login
		}
		prs = append(prs, &protocol.PR{
			ID:           protocol.FormatPRID(c.host, repo, item.Number),
			Host:         c.host,
			Repo:         repo,
			Number:       item.Number,
			Title:        item.Title,
			URL:          item.HTMLURL,
			Author:       author,
			Role:         protocol.PRRoleReviewer,
			State:        protocol.PRStateWaiting,
			Reason:       protocol.PRReasonReviewNeeded,
			CommentCount: protocol.Ptr(item.Comments),
			ApprovedByMe: true,
		})
	}

	return prs, nil
}

func (c *Client) FetchAll() ([]*protocol.PR, error) {
	prMap := make(map[string]*protocol.PR)

	authored, err := c.SearchAuthoredPRs()
	if err != nil {
		return nil, fmt.Errorf("fetch authored: %w", err)
	}
	for _, pr := range authored {
		prMap[pr.ID] = pr
	}

	reviewRequested, err := c.SearchReviewRequestedPRs()
	if err != nil {
		return nil, fmt.Errorf("fetch review requests: %w", err)
	}
	reviewRequestedSet := make(map[string]bool)
	for _, pr := range reviewRequested {
		reviewRequestedSet[pr.ID] = true
		if existing, ok := prMap[pr.ID]; ok {
			existing.CommentCount = pr.CommentCount
		} else {
			prMap[pr.ID] = pr
		}
	}

	reviewedByMe, err := c.SearchReviewedByMePRs()
	if err != nil {
		reviewedByMe = nil
	}
	for _, pr := range reviewedByMe {
		if existing, ok := prMap[pr.ID]; ok {
			existing.CommentCount = pr.CommentCount
			if !reviewRequestedSet[pr.ID] && existing.Role == protocol.PRRoleReviewer {
				existing.ApprovedByMe = true
			}
		} else {
			pr.ApprovedByMe = true
			prMap[pr.ID] = pr
		}
	}

	var allPRs []*protocol.PR
	for _, pr := range prMap {
		allPRs = append(allPRs, pr)
	}

	if err := c.setMergeQueueEntries(allPRs); err != nil {
		c.logf("merge queue entries unavailable on %s: %v", c.host, err)
	}

	return allPRs, nil
}

type PRDetails struct {
	Mergeable      *bool
	MergeableState string
	CIStatus       string
	ReviewStatus   string
	HeadSHA        string
	HeadBranch     string
}

type PullRequestSnapshot struct {
	Number         int
	URL            string
	Title          string
	Body           string
	Author         string
	Draft          bool
	State          string
	Merged         bool
	Mergeable      *bool
	MergeableState string
	HeadSHA        string
	HeadRef        string
	HeadRepository string
	BaseSHA        string
	BaseRef        string
	BaseRepository string
}

func (c *Client) FetchPullRequestSnapshot(repo string, number int) (*PullRequestSnapshot, error) {
	body, err := c.conditionalGet(context.Background(), fmt.Sprintf("/repos/%s/pulls/%d", repo, number))
	if apiErr := (*APIError)(nil); errors.As(err, &apiErr) && apiErr.StatusCode == http.StatusNotFound {
		return nil, fmt.Errorf("fetch pull request snapshot: %w: %w", ErrNotFound, err)
	}
	if err != nil {
		return nil, fmt.Errorf("fetch pull request snapshot: %w", err)
	}
	var response struct {
		Number         int    `json:"number"`
		HTMLURL        string `json:"html_url"`
		Title          string `json:"title"`
		Body           string `json:"body"`
		Draft          bool   `json:"draft"`
		State          string `json:"state"`
		Merged         bool   `json:"merged"`
		Mergeable      *bool  `json:"mergeable"`
		MergeableState string `json:"mergeable_state"`
		User           struct {
			Login string `json:"login"`
		} `json:"user"`
		Head struct {
			SHA  string `json:"sha"`
			Ref  string `json:"ref"`
			Repo struct {
				FullName string `json:"full_name"`
			} `json:"repo"`
		} `json:"head"`
		Base struct {
			SHA  string `json:"sha"`
			Ref  string `json:"ref"`
			Repo struct {
				FullName string `json:"full_name"`
			} `json:"repo"`
		} `json:"base"`
	}
	if err := json.Unmarshal(body, &response); err != nil {
		return nil, fmt.Errorf("parse pull request snapshot: %w", err)
	}
	return &PullRequestSnapshot{
		Number: response.Number, URL: response.HTMLURL, Title: response.Title, Body: response.Body,
		Author: response.User.Login, Draft: response.Draft, State: response.State, Merged: response.Merged,
		Mergeable: response.Mergeable, MergeableState: response.MergeableState,
		HeadSHA: response.Head.SHA, HeadRef: response.Head.Ref, HeadRepository: response.Head.Repo.FullName,
		BaseSHA: response.Base.SHA, BaseRef: response.Base.Ref, BaseRepository: response.Base.Repo.FullName,
	}, nil
}

func (c *Client) RepoVisibility(repo string) (string, error) {
	body, err := c.doRequest("GET", "/repos/"+repo, nil)
	if err != nil {
		return "", fmt.Errorf("fetch repo visibility: %w", err)
	}
	var repoData struct {
		Private bool `json:"private"`
	}
	if err := json.Unmarshal(body, &repoData); err != nil {
		return "", fmt.Errorf("parse repo visibility: %w", err)
	}
	if repoData.Private {
		return "private", nil
	}
	return "public", nil
}

func (c *Client) FetchPRDetails(repo string, number int) (*PRDetails, error) {
	prPath := fmt.Sprintf("/repos/%s/pulls/%d", repo, number)
	prBody, err := c.conditionalGet(context.Background(), prPath)
	if err != nil {
		return nil, fmt.Errorf("fetch PR: %w", err)
	}

	var prData struct {
		Mergeable      *bool  `json:"mergeable"`
		MergeableState string `json:"mergeable_state"`
		Head           struct {
			SHA string `json:"sha"`
			Ref string `json:"ref"`
		} `json:"head"`
	}
	if err := json.Unmarshal(prBody, &prData); err != nil {
		return nil, fmt.Errorf("parse PR: %w", err)
	}

	details := &PRDetails{
		Mergeable:      prData.Mergeable,
		MergeableState: prData.MergeableState,
		HeadSHA:        prData.Head.SHA,
		HeadBranch:     prData.Head.Ref,
	}

	details.CIStatus = CIStatusFromMergeableState(prData.MergeableState)
	details.ReviewStatus, err = c.FetchPullRequestReviewStatus(repo, number)
	if err != nil {
		return nil, fmt.Errorf("fetch reviews: %w", err)
	}

	return details, nil
}

func CIStatusFromMergeableState(mergeableState string) string {
	switch mergeableState {
	case "clean":
		return "success"
	case "blocked", "unstable":
		return "pending"
	case "dirty":
		return "failure"
	default:
		return "none"
	}
}

func (c *Client) FetchPullRequestReviewStatus(repo string, number int) (string, error) {
	body, err := c.conditionalGet(context.Background(), fmt.Sprintf("/repos/%s/pulls/%d/reviews", repo, number))
	if err != nil {
		return "", fmt.Errorf("fetch PR reviews: %w", err)
	}
	var reviews []struct {
		State string `json:"state"`
	}
	if err := json.Unmarshal(body, &reviews); err != nil {
		return "", fmt.Errorf("parse PR reviews: %w", err)
	}
	return computeReviewStatus(reviews), nil
}

func computeReviewStatus(reviews []struct {
	State string `json:"state"`
}) string {
	if len(reviews) == 0 {
		return "none"
	}

	hasApproved := false
	hasChangesRequested := false
	for _, review := range reviews {
		if review.State == "COMMENTED" {
			continue
		}
		if review.State == "APPROVED" {
			hasApproved = true
		}
		if review.State == "CHANGES_REQUESTED" {
			hasChangesRequested = true
		}
	}

	if hasChangesRequested {
		return "changes_requested"
	}
	if hasApproved {
		return "approved"
	}
	return "pending"
}

func (c *Client) ApprovePR(repo string, number int) error {
	path := fmt.Sprintf("/repos/%s/pulls/%d/reviews", repo, number)
	body := map[string]string{
		"event": "APPROVE",
	}

	_, err := c.doRequest("POST", path, body)
	if err != nil {
		return fmt.Errorf("approve PR: %w", err)
	}

	return nil
}

func (c *Client) MergePR(repo string, number int, method string) error {
	validMethods := map[string]bool{
		"squash": true,
		"merge":  true,
		"rebase": true,
	}
	if !validMethods[method] {
		return fmt.Errorf("invalid merge method %q, must be squash, merge, or rebase", method)
	}

	path := fmt.Sprintf("/repos/%s/pulls/%d/merge", repo, number)
	body := map[string]string{
		"merge_method": method,
	}

	_, err := c.doRequest("PUT", path, body)
	if err != nil {
		return fmt.Errorf("merge PR: %w", err)
	}

	return nil
}

func (c *Client) Host() string {
	return c.host
}

type MergedPullRequest struct {
	Number   int
	URL      string
	HeadRef  string
	HeadSHA  string
	BaseRef  string
	MergedAt string
}

const mergedPullRequestPageLimit = 3

func (c *Client) ListMergedPullRequests(repo string) ([]MergedPullRequest, error) {
	return c.ListMergedPullRequestsContext(context.Background(), repo)
}

func (c *Client) ListMergedPullRequestsContext(ctx context.Context, repo string) ([]MergedPullRequest, error) {
	var merged []MergedPullRequest
	for page := 1; page <= mergedPullRequestPageLimit; page++ {
		path := fmt.Sprintf("/repos/%s/pulls?state=closed&sort=updated&direction=desc&per_page=100&page=%d", repo, page)
		body, err := c.doRequestContext(ctx, "GET", path, nil)
		if err != nil {
			return nil, fmt.Errorf("list merged pull requests: %w", err)
		}
		var response []struct {
			Number   int    `json:"number"`
			HTMLURL  string `json:"html_url"`
			MergedAt string `json:"merged_at"`
			Head     struct {
				Ref string `json:"ref"`
				SHA string `json:"sha"`
			} `json:"head"`
			Base struct {
				Ref string `json:"ref"`
			} `json:"base"`
		}
		if err := json.Unmarshal(body, &response); err != nil {
			return nil, fmt.Errorf("parse merged pull requests: %w", err)
		}
		for _, pr := range response {
			if pr.MergedAt == "" {
				continue
			}
			merged = append(merged, MergedPullRequest{
				Number: pr.Number, URL: pr.HTMLURL, HeadRef: pr.Head.Ref, HeadSHA: pr.Head.SHA,
				BaseRef: pr.Base.Ref, MergedAt: pr.MergedAt,
			})
		}
		if len(response) < 100 {
			break
		}
	}
	return merged, nil
}
