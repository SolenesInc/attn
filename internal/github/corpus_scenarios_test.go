package github

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strings"
)

func answered(status int, body string, headers ...string) corpusAnswer {
	answer := corpusAnswer{Status: status, Body: body, Headers: map[string]string{"Content-Type": "application/json"}}
	for at := 0; at < len(headers); at += 2 {
		answer.Headers[headers[at]] = headers[at+1]
	}
	return answer
}

func ok(body string, headers ...string) corpusAnswer { return answered(200, body, headers...) }

func limited(remaining, used, reset string) []string {
	return []string{"X-RateLimit-Resource", "core", "X-RateLimit-Remaining", remaining, "X-RateLimit-Used", used, "X-RateLimit-Reset", reset}
}

func corpusScenarios() []corpusScenario {
	s := func(step ...string) []string { return step }
	call := func(name string, steps ...[]string) corpusScenario { return corpusScenario{Name: name, Steps: steps} }
	return append(append(append([]corpusScenario{
		call("hosts of gh",
			s("apiURL", "github.com", ""), s("apiURL", " GitHub.com ", ""), s("apiURL", "github.com", "api.other.com/"),
			s("apiURL", "Acme.ghe.com", ""), s("apiURL", ".ghe.com", ""), s("apiURL", "acme.ghe.com", " api.acme.ghe.com// "),
			s("apiURL", "git.corp.com", ""), s("apiURL", "Git.corp.com", "api.corp.com"), s("apiURL", "", ""),
			s("hosts", `{}`), s("hosts", `null`), s("hosts", `{"hosts":null}`), s("hosts", `{"hosts":{"github.com":null,"b.com":[null]}}`),
			s("hosts", `{"hosts":{"github.com":[
				{"state":"error","active":true,"user":"broken"},{"state":"success","user":"first"},
				{"state":"success","active":true,"login":"second"},{"state":"success","active":true,"user":"third"}
			],"git.corp.com":[{"state":"success","active":"yes","user":{"login":"nested"}}],"acme.ghe.com":[{"state":"timeout","login":"x"}]}}`),
			s("hosts", `{"hosts":{"github.com":[{"state":"success","user":"","login":"unused"},{"state":"success","active":true,"user":7}]}}`),
			s("hosts", `{"hosts":{"github.com":[{"state":"success","user":"\ud83d"}]}}`),
		),
		call("versions of gh",
			s("version", "gh version 2.81.0 (2026-01-01)\nhttps://github.com/cli/cli/releases/tag/v2.81.0\n"),
			s("version", "warning\ngh version 2.81.12\n"), s("version", "gh version 2.81\n"), s("version", "gh version 2.81.\n"),
			s("version", " gh version 2.81.0"), s("version", "gh version 2.x.0\ngh version 3.0.0-rc.1"), s("version", ""),
			s("compare", "2.81.0", "2.81.0"), s("compare", "v2.9.0", "2.10.0"), s("compare", "2.10", "2.10.0"), s("compare", "2.10.1", " 2.10 "),
			s("compare", "2.10.0-rc1", "2.10.0"), s("compare", "2.10rc1.0", "2.10.0"), s("compare", "3", "2.99.99"), s("compare", "2..1", "2.0.0"),
			s("compare", "", "1"), s("compare", "v", "1"), s("compare", "1", "a.b"), s("compare", "2.99999999999999999999", "1"),
		),
		call("what a request counts as",
			s("endpoint", "/graphql"), s("endpoint", "/api/graphql"), s("endpoint", "/search/issues"), s("endpoint", "/api/v3/search/issues"),
			s("endpoint", "/x/search/issues"), s("endpoint", "/search"), s("endpoint", "/repos/o/r/pulls"), s("endpoint", "/repos/o/r/pulls/"),
			s("endpoint", "/repos/o/r/pulls/7"), s("endpoint", "/api/v3/repos/o/r/pulls/7/reviews"), s("endpoint", "/repos/o/r/pulls/7/reviews/"),
			s("endpoint", "/repos/o/r/pulls/x/reviews"), s("endpoint", "/repos/o/r/pulls/7/merge"), s("endpoint", "/repos/o/r/pullsx"),
			s("endpoint", "/repos//r/pulls"), s("endpoint", "repos/o/r/pulls"), s("endpoint", "/repos/o/r"), s("endpoint", "/repos/repos/o/r/pulls"), s("endpoint", ""),
			s("repo", "https://api.github.com/repos/o/r"), s("repo", "https://git.corp.com/api/v3/repos/o/r"), s("repo", "https://api.github.com/repos/o/r/"),
			s("repo", "https://api.github.com/repos/o"), s("repo", "/repos/o/r"), s("repo", "repos/o/r"), s("repo", "/repos//r"), s("repo", ""),
			s("ci", "clean"), s("ci", "blocked"), s("ci", "unstable"), s("ci", "dirty"), s("ci", "behind"), s("ci", ""),
			s("onlyReads", "query A{a}"), s("onlyReads", "{a}"), s("onlyReads", "\n query($a:Int){a}"), s("onlyReads", "mutation A{a}"),
			s("onlyReads", "subscription A{a}"), s("onlyReads", "queryA{a}"), s("onlyReads", ""), s("onlyReads", pullRequestReadinessQuery),
		),
		call("clients",
			s("new", "github.com", "", "ghp_x"), s("new", "git.corp.com", "", "t"), s("new", "acme.ghe.com", "", "t"), s("new", "x", "https://h:8443/base/", "t"),
			s("new", "x", "https://h/api/v3", "t"), s("new", "x", "https://h/api/v3/", "t"), s("new", "github.com", "", ""), s("new", "github.com", "", "test-token"),
			s("new", "git.corp.com", "", "test-token"),
		),
		call("the pace of requests",
			s("limiter", "r0", "r0", "r0", "r0", "r0", "r500", "r500", "r9000", "r9000", "r9000", "r9000"),
			s("limiter", "r0", "r0", "r0", "r0", "c3@100", "r100", "r100"),
			s("limiter", "r0", "r0", "r0", "r0", "r0", "r0", "c3@100", "r100", "c5@200", "r200", "r250"),
			s("limiter", "r0", "r0", "r0", "r0", "r0", "c4@0", "c3@0", "r0", "r0"),
			s("limiter", "r0", "r0", "r0", "r0", "c3@1500", "r1500", "r1000", "r2000"),
			s("limiter", "r1000", "r0", "r0", "r0", "r333", "c0@0", "r7", "r1234", "c5@1300", "r1301"),
		),
		{
			Name: "a request that waits for its turn",
			Steps: [][]string{s("limit", "core"), s("visibility", "o/r"), s("drain"), s("cancel"), s("merged", "o/r"), s("graphql", "query{a}"),
				s("stop"), s("visibility", "o/r"), s("limit", "core")},
			Answers: []corpusAnswer{ok(`{"private":true}`)},
		},
		{Name: "a context that has ended", Steps: [][]string{s("cancel"), s("merged", "o/r"), s("graphql", "query{a}")}},
	}, searchScenarios()...), pullRequestScenarios()...), append(graphScenarios(), wireScenarios()...)...)
}

func searchItems(items ...string) string {
	return fmt.Sprintf(`{"total_count":%d,"incomplete_results":false,"items":[%s]}`, len(items), strings.Join(items, ","))
}

func searchItemOf(repo string, number, comments int, more string) string {
	return fmt.Sprintf(`{"number":%d,"title":"T <%d>","html_url":"https://github.com/%s/pull/%d","repository_url":"https://api.github.com/repos/%s","comments":%d,"user":{"login":"octo"},"pull_request":{"url":"x"}%s}`,
		number, number, repo, number, repo, comments, more)
}

func searchScenarios() []corpusScenario {
	one := searchItemOf("acme/shop", 1, 3, "")
	draft := searchItemOf("acme/shop", 2, 0, `,"draft":true`)
	ghost := `{"number":9,"title":null,"html_url":"u","repository_url":"odd","user":null}`
	unavailable := answered(503, `{"message":"no"}`)
	return []corpusScenario{
		{
			Name:    "searches",
			Steps:   [][]string{{"authored"}, {"requested"}, {"reviewed"}, {"authored"}, {"authored"}, {"authored"}},
			Answers: []corpusAnswer{ok(searchItems(one, draft)), ok(searchItems(ghost)), ok(searchItems(one)), ok("null"), ok(`{"items":null}`), unavailable},
		},
		{
			Name:  "all of one pull request",
			Steps: [][]string{{"all"}},
			Answers: []corpusAnswer{ok(searchItems(one)), ok(searchItems(searchItemOf("acme/shop", 1, 4, ""))), ok(searchItems(searchItemOf("acme/shop", 1, 5, ""))),
				ok(`{"data":{"p0":{"pullRequest":{"mergeQueueEntry":{"state":"queued","position":2}}}}}`)},
		},
		{
			Name:  "all of several pull requests",
			Steps: [][]string{{"all"}, {"all"}},
			Answers: []corpusAnswer{
				ok(searchItems(one, searchItemOf("acme/api", 12, 0, ""))), ok(searchItems(searchItemOf("acme/api", 12, 8, ""), searchItemOf("b/c", 3, 1, ""))),
				ok(searchItems(searchItemOf("b/c", 3, 2, ""), searchItemOf("b/d", 4, 1, ""))), {Status: 200, Queue: true},
				ok(searchItems(one, searchItemOf("acme/api", 12, 0, ""))), ok(searchItems()), unavailable, answered(404, `{"message":"Not Found"}`),
			},
		},
		{
			Name:    "a pull request that is listed twice",
			Steps:   [][]string{{"all"}},
			Answers: []corpusAnswer{ok(searchItems(one, searchItemOf("acme/shop", 1, 9, ""))), ok(searchItems()), ok(searchItems()), ok(`{"data":{}}`)},
		},
		{
			Name:    "half of a character",
			Steps:   [][]string{{"authored"}},
			Answers: []corpusAnswer{ok(searchItems(strings.Replace(one, "T <1>", `T \ud83d`, 1)))},
		},
		{
			Name:    "all of nothing",
			Steps:   [][]string{{"all"}, {"all"}, {"all"}},
			Answers: []corpusAnswer{ok(searchItems()), ok(searchItems()), ok(searchItems()), unavailable, ok(searchItems()), unavailable},
		},
		{
			Name:  "a merge queue that is not told",
			Steps: [][]string{{"all"}, {"all"}},
			Answers: []corpusAnswer{ok(searchItems(one)), ok(searchItems()), ok(searchItems()), ok(`{"data":{"p0":null,"p1":{"pullRequest":null}},"errors":[{"message":"x"}]}`),
				ok(searchItems(one)), ok(searchItems()), ok(searchItems()), ok(`{"data":{"p0":{"pullRequest":{"mergeQueueEntry":null}}}}`)},
		},
	}
}

func pullRequestScenarios() []corpusScenario {
	pull := `{"number":7,"html_url":"https://github.com/o/r/pull/7","title":"T","body":"B","draft":true,"state":"open","merged":false,"mergeable":true,"mergeable_state":"clean",
		"user":{"login":"octo"},"head":{"sha":"h1","ref":"topic","repo":{"full_name":"fork/r"}},"base":{"sha":"b1","ref":"main","repo":{"full_name":"o/r"}}}`
	bare := `{"number":8,"html_url":"u","title":"T","body":null,"state":"closed","merged":true,"mergeable":null,"mergeable_state":"unknown","user":null,
		"head":{"sha":"h2","ref":"topic","repo":null},"base":{"sha":"b1","ref":"main","repo":{"full_name":"o/r"}}}`
	missing := answered(404, `{"message":"Not Found"}`)
	var page []string
	for number := range 100 {
		merged := `"2026-01-02T03:04:05Z"`
		if number%40 != 0 {
			merged = "null"
		}
		page = append(page, fmt.Sprintf(`{"number":%d,"html_url":"u","merged_at":%s,"head":{"ref":"t%d","sha":"s"},"base":{"ref":"main"}}`, number, merged, number))
	}
	full := ok("[" + strings.Join(page, ",") + "]")
	short := ok("[" + page[0] + "," + page[1] + "]")
	return []corpusScenario{
		{
			Name:    "snapshots",
			Steps:   [][]string{{"snapshot", "o/r", "7"}, {"snapshot", "o/r", "8"}, {"snapshot", "o/r", "9"}, {"snapshot", "o/r", "10"}, {"snapshot", "o/r", "7"}},
			Answers: []corpusAnswer{ok(pull), ok(bare), missing, answered(500, "oops"), ok("null")},
		},
		{
			Name:    "details",
			Steps:   [][]string{{"details", "o/r", "7"}, {"details", "o/r", "8"}, {"details", "o/r", "9"}, {"details", "o/r", "7"}},
			Answers: []corpusAnswer{ok(pull), ok("[]"), ok(bare), ok(`[{"state":"APPROVED"},{"state":"COMMENTED"}]`), missing, ok(pull), missing},
		},
		{
			Name:    "reviews",
			Steps:   [][]string{{"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "2"}, {"reviewStatus", "o/r", "3"}, {"reviewStatus", "o/r", "4"}},
			Answers: []corpusAnswer{ok(`[{"state":"APPROVED"},{"state":"CHANGES_REQUESTED"}]`), ok(`[{"state":"COMMENTED"}]`), ok("null"), ok(`[{"state":null}]`)},
		},
		{
			Name: "answers kept by their ETag",
			Steps: [][]string{{"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "2"}, {"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "1"},
				{"reviewStatus", "o/r", "1"}, {"reviewStatus", "o/r", "1"}},
			Answers: []corpusAnswer{ok(`[{"state":"APPROVED"}]`, "ETag", `W/"one"`), answered(304, "", "ETag", `W/"other"`), ok("[]"),
				ok("[]", "ETag", `"two"`), answered(304, ""), answered(500, "oops"), ok("[]"), ok("[]")},
		},
		{
			Name:    "changes",
			Steps:   [][]string{{"visibility", "o/r"}, {"visibility", "o/r"}, {"visibility", "o/r"}, {"approve", "o/r", "7"}, {"merge", "o/r", "7", "squash"}, {"merge", "o/r", "7", "fast"}, {"merge", "o/r", "7", "merge"}, {"approve", "o/r", "8"}},
			Answers: []corpusAnswer{ok(`{"private":true}`), ok(`{}`), missing, ok(`{"id":1}`), ok(`{"merged":true}`), answered(405, `{"message":"Not <mergeable>"}`), answered(422, "")},
		},
		{
			Name:    "merged pull requests",
			Steps:   [][]string{{"merged", "o/r"}, {"merged", "o/r"}, {"merged", "o/r"}},
			Answers: []corpusAnswer{full, short, full, full, full, full, missing},
		},
	}
}

func inRepository(fields map[string]string) string {
	text, first := "", true
	for _, name := range []string{"number", "url", "title", "viewerDidAuthor", "state", "isDraft", "merged", "headRefOid", "headRefName", "mergeStateStatus", "reviewDecision",
		"reactions", "latestOpinionatedReviews", "reviews", "reviewRequests", "commits", "comments", "reviewThreads"} {
		if value, known := fields[name]; known {
			if !first {
				text += ","
			}
			text, first = text+fmt.Sprintf("%q:%s", name, value), false
		}
	}
	return `{"data":{"repository":{"pullRequest":{` + text + "}}}}"
}

func nodes(next string, items ...string) string {
	cursor := "null"
	if next != "" {
		cursor = fmt.Sprintf("%q", next)
	}
	return fmt.Sprintf(`{"nodes":[%s],"pageInfo":{"hasNextPage":%v,"endCursor":%s}}`, strings.Join(items, ","), next != "", cursor)
}

func review(id, author, state, at, body string) string {
	text, _ := json.Marshal(body)
	return fmt.Sprintf(`{"id":%q,"state":%q,"bodyText":%s,"submittedAt":%s,"author":%s,"viewerDidAuthor":%v}`, id, state, text, at, author, id == "own")
}

func checks(next string, items ...string) string {
	return fmt.Sprintf(`{"nodes":[{"commit":{"statusCheckRollup":{"contexts":%s}}}]}`, nodes(next, items...))
}

func graphScenarios() []corpusScenario {
	user := func(login string) string { return fmt.Sprintf(`{"__typename":"User","login":%q}`, login) }
	bot := func(login string) string { return fmt.Sprintf(`{"__typename":"Bot","login":%q}`, login) }
	base := map[string]string{"number": "7", "url": `"u"`, "title": `"T"`, "viewerDidAuthor": "true", "state": `"OPEN"`, "isDraft": "false", "merged": "false",
		"headRefOid": `"h1"`, "headRefName": `"topic"`, "mergeStateStatus": `"clean"`, "reviewDecision": "null"}
	with := func(from map[string]string, more ...string) map[string]string {
		fields := maps.Clone(from)
		for at := 0; at < len(more); at += 2 {
			fields[more[at]] = more[at+1]
		}
		return fields
	}
	head := map[string]string{"headRefOid": `"h1"`}
	thumb := `{"id":"1","content":"thumbs_up","user":` + bot("chatgpt-codex-connector") + "}"
	eyes := `{"id":"2","content":"EYES","user":` + bot("chatgpt-codex-connector[bot]") + "}"
	stranger := `{"id":"3","content":"EYES","user":` + user("someone") + "}"
	run := func(id, name, status, conclusion string) string {
		return fmt.Sprintf(`{"__typename":"CheckRun","id":%q,"name":%q,"status":%q,"conclusion":%s,"detailsUrl":"d"}`, id, name, status, conclusion)
	}
	status := func(id, context, state string) string {
		return fmt.Sprintf(`{"__typename":"StatusContext","id":%q,"context":%q,"state":%q,"targetUrl":null}`, id, context, state)
	}
	var runs []string
	for at, conclusion := range []string{`"SUCCESS"`, `"neutral"`, `"SKIPPED"`, `"FAILURE"`, `"CANCELLED"`, `"TIMED_OUT"`, `"ACTION_REQUIRED"`, `"STARTUP_FAILURE"`, `"STALE"`, "null", `"NEW"`} {
		runs = append(runs, run(fmt.Sprint(at), fmt.Sprintf("run %02d", 20-at), "completed", conclusion))
	}
	runs = append(runs, run("p", "pending", "IN_PROGRESS", "null"), status("s", "lint", "success"), status("e", "deploy", "ERROR"), status("f", "ci", "FAILURE"), status("q", "queue", "EXPECTED"))
	early, late := `"2026-01-01T00:00:00Z"`, `"2026-01-01T23:00:00.5Z"`
	comment := func(id, author, at, place string) string {
		return fmt.Sprintf(`{"id":%q,"bodyText":"said <%s>","createdAt":%s,"author":%s,"viewerDidAuthor":%v%s}`, id, id, at, author, id == "own", place)
	}
	thread := func(id, resolved, comments string) string {
		return fmt.Sprintf(`{"id":%q,"isResolved":%s,"comments":%s}`, id, resolved, comments)
	}
	read := []string{"readiness", "o/r", "7"}
	hear := []string{"feedback", "o/r", "7"}
	notFound := func(path string) corpusAnswer {
		return ok(`{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","path":` + path + `,"message":"Could not resolve"}]}`)
	}
	return []corpusScenario{
		{
			Name:  "readiness of one page",
			Steps: [][]string{read, read, read},
			Answers: []corpusAnswer{
				ok(inRepository(with(base, "reactions", nodes("", stranger, thumb, "null"), "reviewRequests", nodes("",
					`{"requestedReviewer":{"__typename":"Team","slug":"core"}}`, `{"requestedReviewer":null}`, `{"requestedReviewer":`+bot("dependabot")+"}", `{"requestedReviewer":`+user(" amy ")+"}"),
					"commits", checks("", runs...), "reviewDecision", `"approved"`))),
				ok(inRepository(with(base, "reactions", nodes("", eyes), "state", `"MERGED"`, "merged", "true", "isDraft", "true", "commits", `{"nodes":[{"commit":{"statusCheckRollup":null}}]}`))),
				ok(inRepository(with(base, "commits", `{"nodes":[]}`, "viewerDidAuthor", "null"))),
			},
		},
		{
			Name:  "opinions and the history that replaces them",
			Steps: [][]string{read},
			Answers: []corpusAnswer{ok(inRepository(with(base,
				"latestOpinionatedReviews", nodes("",
					review("a1", user("Ann"), "approved", early, "good"), review("b1", user("bob"), "APPROVED", early, ""), review("c1", user("cid"), "CHANGES_REQUESTED", late, "fix"),
					review("d1", user("dot"), "APPROVED", early, ""), review("e1", user("eve"), "APPROVED", early, ""), review("f1", user("fay"), "APPROVED", early, ""), review("f2", user("FAY"), "APPROVED", late, ""),
					review("g1", "null", "APPROVED", early, ""), review("h1", bot("hal"), "APPROVED", "null", "")),
				"reviews", nodes("",
					review("a1", user("Ann"), "APPROVED", early, ""), review("a2", user("ann"), "COMMENTED", late, ""), review("b2", user("bob"), "dismissed", late, ""), review("c2", user("cid"), "APPROVED", early, ""),
					review("d2", user("dot"), "CHANGES_REQUESTED", late, ""), review("e2", user("eve"), "APPROVED", early, ""), review("h2", bot("hal[bot]"), "APPROVED", early, "")))))},
		},
		{
			Name:  "readiness of many pages",
			Steps: [][]string{read},
			Answers: []corpusAnswer{
				ok(inRepository(with(base, "reactions", nodes("r2", stranger), "latestOpinionatedReviews", nodes("o2"), "reviews", nodes("h2"), "reviewRequests", nodes("q2"), "commits", checks("c2", runs[0])))),
				ok(inRepository(with(head, "reactions", nodes("r3", thumb)))), ok(inRepository(with(head, "reactions", nodes("", eyes)))),
				ok(inRepository(with(head, "latestOpinionatedReviews", nodes("", review("a1", user("ann"), "APPROVED", early, ""))))),
				ok(inRepository(with(head, "reviews", nodes("", review("a2", user("ann"), "DISMISSED", late, ""))))),
				ok(inRepository(with(head, "reviewRequests", nodes("", `{"requestedReviewer":`+user("bob")+"}")))),
				ok(inRepository(with(head, "commits", checks("", runs[3], runs[12])))),
			},
		},
		{
			Name:  "pages that go wrong",
			Steps: [][]string{read, read, read, read, read, read, read},
			Answers: []corpusAnswer{
				ok(inRepository(with(base, "reactions", nodes("r2")))), ok(inRepository(map[string]string{"headRefOid": `"h2"`})),
				ok(inRepository(with(base, "latestOpinionatedReviews", `{"nodes":[],"pageInfo":{"hasNextPage":true,"endCursor":null}}`))),
				ok(inRepository(with(base, "reviews", nodes("h2")))), answered(502, "bad"),
				ok(inRepository(with(base, "reviewRequests", nodes("q2")))), ok(`{"data":null,"errors":[{"message":"first"},{"message":"second"}]}`),
				ok(inRepository(with(base, "commits", checks("c2")))), ok(inRepository(with(head, "commits", `{"nodes":[]}`))),
				ok(inRepository(with(base, "commits", checks("c2")))), ok(`{"data":{"repository":{"pullRequest":null}}}`),
				ok(inRepository(with(base, "commits", checks("c2")))), notFound(`["repository","pullRequest"]`),
			},
		},
		{
			Name:  "pull requests that are not there",
			Steps: [][]string{read, read, read, read, read, read, hear, hear, {"readiness", "o", "7"}, {"readiness", "/o/r/", "7"}, {"feedback", "o/r/x", "7"}, {"readiness", "o//r", "7"}},
			Answers: []corpusAnswer{notFound(`["repository"]`), notFound(`["repository","pullRequest"]`), notFound(`["repository","pullRequest","commits"]`), notFound(`[null,3]`), notFound("null"), ok("{}"),
				notFound(`["repository"]`), ok("{}"), ok(inRepository(base))},
		},
		{
			Name:  "feedback of one page",
			Steps: [][]string{hear, hear},
			Answers: []corpusAnswer{
				ok(inRepository(map[string]string{
					"comments": nodes("", comment("c2", user("bob"), late, ""), comment("own", user("me"), early, ""), comment("c0", "null", "null", "")),
					"reviews":  nodes("", review("r1", bot("codex"), "COMMENTED", early, "look"), review("r2", user("bob"), "APPROVED", early, " \n"), review("r0", user("x"), "PENDING", "null", "later")),
					"reviewThreads": nodes("", thread("t2", "false", nodes("", comment("i1", user("bob"), late, `,"path":"a.go","line":3,"originalLine":2`), comment("i2", user("ann"), late, `,"path":"a.go","line":null,"originalLine":2`))),
						thread("t1", "true", nodes("", comment("own", user("me"), early, `,"path":"b.go","line":null,"originalLine":null`))), thread("t0", "false", nodes("")), thread("t3", "false", nodes("", comment("i3", user("bob"), late, `,"path":null,"line":4`)))),
				})),
				ok(inRepository(map[string]string{"comments": nodes("")})),
			},
		},
		{
			Name:  "feedback of many pages",
			Steps: [][]string{hear},
			Answers: []corpusAnswer{
				ok(inRepository(map[string]string{"comments": nodes("c2", comment("a", user("bob"), late, "")), "reviews": nodes("r2"), "reviewThreads": nodes("t2", thread("t1", "false", nodes("i2", comment("i1", user("bob"), early, ""))))})),
				ok(inRepository(map[string]string{"comments": nodes("", comment("b", user("bob"), early, ""))})),
				ok(inRepository(map[string]string{"reviews": nodes("", review("r", user("bob"), "APPROVED", late, "ok"))})),
				ok(inRepository(map[string]string{"reviewThreads": nodes("", thread("t0", "true", nodes("")))})),
				ok(`{"data":{"node":{"comments":` + nodes("i3", comment("i2", user("ann"), late, "")) + "}}}"), ok(`{"data":{"node":{"comments":` + nodes("", comment("i3", user("ann"), late, "")) + "}}}"),
			},
		},
		{
			Name:  "feedback that goes wrong",
			Steps: [][]string{hear, hear, hear, hear, hear, hear, hear},
			Answers: []corpusAnswer{
				ok(inRepository(map[string]string{"comments": `{"pageInfo":{"hasNextPage":true}}`})),
				ok(inRepository(map[string]string{"reviews": nodes("r2")})), ok(`{"errors":[{"type":"NOT_FOUND","path":["repository"],"message":"gone"}]}`),
				ok(inRepository(map[string]string{"reviewThreads": nodes("t2")})), ok("{}"),
				ok(inRepository(map[string]string{"reviewThreads": nodes("", thread("t1", "false", `{"pageInfo":{"hasNextPage":true}}`))})),
				ok(inRepository(map[string]string{"reviewThreads": nodes("", thread("t1", "false", nodes("i2")))})), answered(500, "oops"),
				ok(inRepository(map[string]string{"reviewThreads": nodes("", thread("t1", "false", nodes("i2")))})), ok(`{"data":{"node":null}}`),
				ok(inRepository(map[string]string{"reviewThreads": nodes("", thread("t1", "false", nodes("i2")))})), ok(`{"errors":[{"message":"limit"}]}`),
			},
		},
	}
}

func wireScenarios() []corpusScenario {
	look := []string{"visibility", "o/r"}
	private := ok(`{"private":true}`)
	ask := []string{"graphql", "query A{a}"}
	change := []string{"!graphql", "mutation A{a}"}
	short := []string{"!visibility", "o/r"}
	cut := func(how string) corpusAnswer { return corpusAnswer{Cut: how} }
	return []corpusScenario{
		{Name: "under a path", Base: "{URL}/api/v3", Steps: [][]string{look, ask}, Answers: []corpusAnswer{private, ok("{}")}},
		{
			Name:    "a repository that moves around",
			Steps:   [][]string{{"merge", "o/r", "7", "squash"}, {"!visibility", "o/r"}},
			Answers: append([]corpusAnswer{answered(307, "", "Location", "http://[bad")}, slices.Repeat([]corpusAnswer{answered(301, "", "Location", "{URL}/again")}, 10)...),
		},
		{Name: "a compressed answer", Steps: [][]string{look}, Answers: []corpusAnswer{{Status: 200, Gzipped: gzipped(`{"private":true}`)}}},
		{
			Name:  "a repository that moved",
			Steps: [][]string{look, {"approve", "o/r", "7"}, {"merge", "o/r", "7", "squash"}, {"!visibility", "o/r"}},
			Answers: []corpusAnswer{answered(301, "", "Location", "{URL}/repositories/1"), private, answered(307, "", "Location", "/repositories/1/pulls/7/reviews"), ok("{}"),
				answered(307, "", "Location", "{URL}/merged"), ok("{}"), answered(302, "no location")},
		},
		{
			Name: "a kept connection that the other side closed", Counted: true,
			Steps:   [][]string{look, look, ask, look, change, look, ask, look, change},
			Answers: []corpusAnswer{private, cut("close"), private, cut("reset"), ok("{}"), private, cut("reset"), private, cut("reset"), ok("{}"), private, cut("reset")},
		},
		{Name: "a new connection that the other side closed", Counted: true, Steps: [][]string{short, {"!graphql", "query A{a}"}, short}, Answers: []corpusAnswer{cut("close"), cut("reset"), cut("reset")}},
		{
			Name:  "limits and what was spent",
			Steps: [][]string{{"limit", "core"}, look, {"limit", "core"}, look, look, {"limit", "core"}, look, {"limit", "core"}, {"limit", "search"}, look, {"limit", "core"}},
			Answers: []corpusAnswer{
				ok("{}", limited("4000", "10", "1900000000")...), ok("{}", limited("4", "4996", "4000000000")...), answered(403, "slow", limited("0", "5000", "4000000000")...),
				answered(429, "later", "X-RateLimit-Remaining", "0"), ok("{}", limited("3", "x", "1000000000")...),
			},
		},
		{
			Name:  "one line for each window",
			Steps: [][]string{look, {"snapshot", "o/r", "1"}, {"snapshot", "o/r", "1"}, {"details", "o/r", "2"}, {"authored"}, look, look, ask},
			Answers: []corpusAnswer{
				ok("{}", "X-RateLimit-Reset", "1900000000"), ok("{}", "ETag", `"x"`, "X-RateLimit-Reset", "1900000000"), answered(304, "", "X-RateLimit-Reset", "1900000000", "X-RateLimit-Used", "3"),
				ok("{}"), answered(502, "bad"), ok("{}"), answered(403, "no", "X-RateLimit-Remaining", "7"), ok("{}", limited("4999", "1", "1900003600")...),
				ok("{}", "X-RateLimit-Resource", "graphql", "X-RateLimit-Reset", "1900003600"),
			},
		},
	}
}
