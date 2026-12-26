package git

import "strings"

func corpusScenarios() []*scenario {
	var all []*scenario
	add := func(name string, steps ...[]string) {
		all = append(all, &scenario{Name: name, Steps: steps})
	}
	s := func(step ...string) []string { return step }
	each := func(call string, inputs ...string) [][]string {
		var steps [][]string
		for _, input := range inputs {
			steps = append(steps, s(call, input))
		}
		return steps
	}

	add("remotes", append(append(each("parseRemote",
		"https://github.com/alacritty/alacritty.git", "https://github.com/SolenesInc/attn.git", "git@github.com:SolenesInc/attn.git",
		"git@github.com:owner/name", "github.com:owner/name.git", "ssh://git@github.com/owner/name.git", "ssh://git@github.com:2222/owner/name.git",
		"git://github.com/owner/name.git", "https://github.com/owner/name/", "https://x-access-token:secret@GitHub.com/Owner/Name.git",
		"  https://github.com/owner/name.git\n", "https://github.com/owner/my.repo_v2.git", "", "just-a-name", "relative/path/only", "/tmp/first/shop.git",
		"file:///srv/git/team/shop.git", "FILE:///srv/git/team/shop.git", "https://github.com/", "https://github.com/owner", "https://gitlab.example/a/team/shop.git",
		"ai-sandbox:projects/victor/attn-scripted-tiles-live", "alice@example.org:shop.git", "https://github.com/owner/../name", "https:///owner/name",
		"https://github.com//owner/name", "a@b@github.com:o/n", "git@-bad.com:o/n", "git@bad-.com:o/n", "https://github.com/ÖWNER/name", "https://GİTHUB.com/o/n",
		"https://github.com/o/n.git.git", "git@github.com:/o/n.git", "https://github.com:443/o/n", "x://y://z/o/n", "h:o/n:p"),
		each("remoteName", "https://github.com/o/shop.git", "git@github.com:shop.git", "shop", "/srv/shop/", "", ".git")...),
		s("sameRepo", "https://github.com/o/n.git", "git@github.com:O/N"), s("sameRepo", "/srv/a.git", "/srv/a/"), s("sameRepo", "/srv/a", "/srv/b"),
		s("sameRepo", "/srv/a", "https://github.com/o/n"), s("sameRepo", "", ""))...)

	add("repository arguments", append(each("parseRepoArg",
		"github.com/SolenesInc/attn", "git-ssh.caketroll.cloud/platform/victor-cloud", "platform/victor-cloud", " Acme/Calc ", "attn", "ATTN",
		"https://github.com/acme/calc.git", "git@github.com:Acme/Calc.git", "github.com:acme/calc", "file:///srv/git/calc.git", "github.com/acme/calc/extra",
		"github.com/acme/../calc", "acme/", "/calc", "acme/calc tool", "", ".", "..", "a\"b", "é/x", "x@y"),
		each("parseIdentity", "GitHub.com/O/N", " a/b/c\n", "a/b", "a/b/c/d", "a_b/c/d", "", "a//c", "a.b/c/..")...)...)

	add("addresses in logs", append(each("redact",
		"https://user:super-secret-token@example.com/acme/repo.git?token=also-secret#frag", "https://x-access-token:ghp_abc@github.com/acme/repo.git",
		"http://user@example.com/repo.git", "ssh://git:pw@example.com/acme/repo.git", "https://github.com/acme/repo.git", "git@github.com:acme/repo.git",
		"file:///tmp/repo?x=1", "refs/pull/42/head", "--depth", "HTTPS://u@EXAMPLE.com/a%2Fb c", "https://example.com/?", "https://example.com/#", "https://[::1]:8/x?y",
		"https://u@/path", "http.https://github.com/.extraHeader", "https://exa mple.com/", "https://e.com/%zz", "+refs/heads/*:refs/remotes/origin/*"),
		each("url",
			"", "a:b", "a:/b", "a://b", "a://b/c?d#e", "a://b?c", "a://b#c?d", "//h/p", "/p", "p", "p:q/r", "1a:b", ":x", "a b", "/a b", "http://a b/", "http://h/a b", "http://h/%41%2f", "http://h/%4", "http://h/%zz",
			"http://u:p@h:1/x", "http://u%40v@h/", "http://u:p%zz@h/", "http://h:/x", "http://h:80a/", "http://[::1]/", "http://[::1]:80/", "http://[::1%25en0]/", "http://[::1%zz]/", "http://[::1", "http://h/?a=b&c=d#e%20f", "http://h/#a b",
			"http://h/#%zz", "mailto:a@b?c", "http:", "http://", "http:///x", "HTTP://H/X", "http://é/é", "http://h/é?é#é", "http://h/a;b,c:d@e=f&g+h$i!j*k'l(m)", "http://h/[a]", "http://a@b@c/", "http://a:b:c@d/", "*", "?x", "#x", "a://b\x7f", "http://h\x01/",
			"http://h/\x00", "./a:b", "a%20b:c", "http://%41/", "http://%zz/", "http://h/..//.", "x://h/%2F%2f/a", "http://u;v@h/", "http://u v@h/", "file:///a?b")...)...)

	var matches [][]string
	for _, pattern := range []string{"", "*", "?", "a*", "*a", "a*b*c", "[a-c]", "[^a-c]", "[]", "[]a]", "[-]", "[x-]", "[a-", "[a", "\\*", "\\", "[\\-x]", "[\\]a]", "a[", "*.md", "a/*", "*/b", "a?c", "[a-b-c]", "é?", "[é-ü]", "**", "*x*[", "a*[", "*[a]"} {
		for _, name := range []string{"", "a", "abc", "a/b", "axbxc", "-", "x", "*", "b.md", "éa", "ö", "]", "\\"} {
			matches = append(matches, s("match", pattern, name))
		}
	}
	add("path patterns", matches...)
	add("local paths", each("isLocal", "", ".", "..", "a", "a/b", "/a", "a/../b", "a/../../b", "./..", "a/..", "../a", "a/../..", "...", "a//b", "a/./b/../../..")...)

	add("paths that are derived",
		s("expand", "~/x"), s("expand", "~"), s("expand", "~x"), s("expand", "/a/../b"), s("expand", "~/a/../b"), s("expand", ""),
		s("cacheKey", " GitHub.com/Owner/Repo "), s("cacheKey", ""), s("generatePath", "/a/shop", "fix/one two"), s("generatePath", "shop", "x"),
		s("top", "{ROOT}"), s("$", "mkdir -p r/.git r/a/b"), s("top", "{ROOT}/r/a/b"), s("root", "{ROOT}/r/a/b"), s("$", "touch r/.git/HEAD"), s("top", "{ROOT}/r/a/b"), s("root", "{ROOT}/r/a/b"), s("top", "{ROOT}/r/a/gone/x"))

	add("declared output that is made again",
		s("parseRebuildable", "# comment\n\n dist/ \n/web/out\nlogs/*.txt\n*.o\n", "dist", "dist/", "dist/a/b", "web/out/x", "web/outer", "logs/a.txt", "logs/a/b.txt", "a.o", "a/b.o", "a.o/b", "/", ".", ""),
		s("parseRebuildable", "../x"), s("parseRebuildable", ".."), s("parseRebuildable", "."), s("parseRebuildable", "/"), s("parseRebuildable", "a//b"),
		s("parseRebuildable", "a/../b"), s("parseRebuildable", "[a"), s("parseRebuildable", "ok\nb\"ad/./x"), s("parseRebuildable", ""), s("parseRebuildable", "a[", "a["),
		s("$", "repo r; w r/x 1; git -C r add .; git -C r commit -qm x; w r/.attn/rebuildable 'dist/\nout/*\n'; git -C r add .; git -C r commit -qm r"),
		s("rebuildableAt", "{ROOT}/r", "HEAD", "dist", "out/a/", "src"), s("rebuildableAt", "{ROOT}/r", "HEAD~1", "dist"), s("rebuildableAt", "{ROOT}/r", "nope"),
		s("$", "w r/.attn/rebuildable '../up\n'; git -C r commit -qam bad"), s("rebuildableAt", "{ROOT}/r", "HEAD"),
		s("$", "w r/.attn/rebuildable 'out[\\351]\nsrc\n'; git -C r commit -qam bytes"), s("rebuildableAt", "{ROOT}/r", "HEAD", "src"))

	add("the part of a line that matches",
		s("aroundMatch", "short", "x", "10"), s("aroundMatch", strings.Repeat("a", 40)+"needle"+strings.Repeat("b", 40), "NEEDLE", "24"),
		s("aroundMatch", strings.Repeat("é", 30)+"needle"+strings.Repeat("é", 30), "needle", "16"), s("aroundMatch", strings.Repeat("İ", 20)+"needle", "needle", "16"),
		s("aroundMatch", strings.Repeat("a", 40), "zz", "16"), s("aroundMatch", strings.Repeat("a", 40)+"É", "é", "16"), s("aroundMatch", strings.Repeat("世", 20), "世", "8"),
		s("aroundMatch", "needle"+strings.Repeat("a", 40), "needle", "7"), s("aroundMatch", strings.Repeat("a", 40)+"K", "k", "9"))

	add("changes as git prints them",
		s("parseChanges", ":100644 100644 a b M\x00x\x00:100644 100644 a b R100\x00old\x00new\x00:000000 100644 0 b A\x00bin\x003\t1\tx\x000\t0\t\x00old\x00new\x00-\t-\tbin\x00"),
		s("parseChanges", ""), s("parseChanges", ":100644 100644 a b M"), s("parseChanges", ":100644 100644 a b M\x00x\x001\t2\tother\x00"), s("parseChanges", "1\t2\t\x00a"),
		s("megabytes", "0"), s("megabytes", "1048576"), s("megabytes", "52428800"), s("megabytes", "157286"), s("megabytes", "26214400"), s("megabytes", "131072"),
		s("lossToken", "abc", ""), s("lossToken", "abc", "c1,c2", "a", "é/b"), s("lossToken", "", "", "a"))

	add("commands",
		s("$", "repo r; w r/f 'x\n'"),
		s("output", "metadata", "{ROOT}/r", "rev-parse", "--is-inside-work-tree"), s("output", "status", "{ROOT}/r", "status", "--porcelain"),
		s("output", "metadata", "{ROOT}/r", "rev-parse", "--verify", "--quiet", "nope"), s("combined", "metadata", "{ROOT}/r", "rev-parse", "--verify", "nope"),
		s("output", "metadata", "{ROOT}/gone", "status"), s("output", "metadata", "{ROOT}/r/f", "status"),
		s("$", "mkdir closed; chmod 0 closed"), s("output", "metadata", "{ROOT}/closed", "status"), s("$", "chmod 755 closed"), s("noOutput", "metadata", "{ROOT}/r", "rev-parse", "HEAD"),
		s("combined", "metadata", "{ROOT}/r", "-c", "alias.x=!echo out; echo err >&2; echo more; exit 3", "x"), s("combined", "metadata", "{ROOT}/r", "-c", "alias.x=!echo out; echo err >&2; echo more", "x"),
		s("output", "metadata", "{ROOT}/r", "-c", "alias.x=!kill -9 $PPID; exit 0", "x"), s("output", "metadata", "{ROOT}/r", "-c", "alias.x=!echo $PWD $GIT_PREFIX", "x"),
		s("combined", "metadata", "{ROOT}/r", "-c", "alias.x=!(sleep 0.2; echo late) & echo now", "x"), s("ask", "{ROOT}/r", "-c", "alias.x=!i=0; while [ $i -lt 9000 ]; do echo line $i >&2; i=$((i+1)); done; exit 1", "x"), s("ask", "{ROOT}/r", "rev-parse", "--verify", "nope"), s("ask", "{ROOT}/r", "rev-parse", "--verify", "--quiet", "nope"),
		s("stdin", "{ROOT}/r", "a\nb\n", "stripspace", "-c"), s("stdin", "{ROOT}/r", strings.Repeat("long line\n", 7000), "rev-parse", "HEAD"),
		s("timeout", "status", "1ns", "{ROOT}/r", "status", "https://u:p@h/x"), s("timeout", "clone", "90s", "{ROOT}/r", "rev-parse", "HEAD"), s("timeout", "network", "0s", "{ROOT}/r", "status"),
		s("inRepository", "{ROOT}", "GIT_DIR={ROOT}/r/.git,OTHER=1", "rev-parse", "HEAD"), s("!inRepository", "{ROOT}", "", "rev-parse", "HEAD"),
		s("env", "GIT_DIR", "/nowhere"), s("!output", "metadata", "{ROOT}/r", "rev-parse", "HEAD"), s("inRepository", "{ROOT}/r", "", "rev-parse", "--show-prefix", "HEAD"))
	add("commands with an authorization",
		s("$", "repo r"),
		s("authorized", "{ROOT}/r", "https://github.com:443/o/n", "AUTHORIZATION: basic abc", "config", "--get-regexp", "^http"),
		s("authorized", "{ROOT}/r", "https://github.com/o/n", "", "config", "--get-regexp", "^http"), s("authorized", "{ROOT}/r", "http://github.com/o/n", "secret", "status"),
		s("authorized", "{ROOT}/r", "git@github.com:o/n", "secret", "config", "--get-regexp", "^http"), s("authorized", "{ROOT}/r", "ssh://github.com/o/n", "secret", "config", "--get-regexp", "^http"),
		s("authorized", "{ROOT}/r", "https://%zz/", "secret", "status"), s("env", "GIT_CONFIG_COUNT", "1"), s("env", "GIT_CONFIG_KEY_0", "http.proxy"), s("env", "GIT_CONFIG_VALUE_0", "mine"),
		s("authorized", "{ROOT}/r", "https://github.com/o/n", "secret", "config", "--get-regexp", "^http"), s("env", "GIT_CONFIG_COUNT", "x"),
		s("authorized", "{ROOT}/r", "https://github.com/o/n", "secret", "config", "--get-regexp", "^http"))
	add("no git to run", s("$", "repo r; w bin/git '#!/bin/sh\necho planted\n'; w r/bin/git '#!/bin/sh\necho planted\n'; chmod 755 bin/git r/bin/git"),
		s("env", "PATH", "{ROOT}/none"), s("output", "metadata", "{ROOT}/r", "status"), s("branchInfo", "{ROOT}/r"), s("env", "PATH", ""), s("output", "metadata", "{ROOT}/r", "status"))
	add("a context that ended", s("$", "fixture; w wt/late.txt x"), s("save", "{ROOT}/wt", "refs/attn/x", ""), s("cancel"),
		s("output", "metadata", "{ROOT}/main", "status"), s("branchInfo", "{ROOT}/main"), s("refExists", "{ROOT}/main", "HEAD"), s("defaultBranch", "{ROOT}/main"), s("isAncestor", "{ROOT}/main", "HEAD", "HEAD"),
		s("landed", "{ROOT}/main", "main", "feature"), s("root", "{ROOT}/wt"), s("newest", "{ROOT}/wt"), s("resolveCommit", "{ROOT}/main", "HEAD"), s("grep", "{ROOT}/main", "one", "1", "1", "10"),
		s("remove"), s("$", "ls"), s("changedWork", "{ROOT}/wt"), s("checkedOutBranch", "{ROOT}/main"), s("states", "{ROOT}/main"), s("unsaved", "{ROOT}/wt"))

	add("paths through links",
		s("$", "mkdir -p real/nested/wt/sub; ln -s \"$ROOT/real\" link; ln -s \"$ROOT/real/nowhere\" real/dangling; ln -s loop loop; w file x"),
		s("canonicalize", "{ROOT}/link/nested/wt/sub"), s("canonicalize", "{ROOT}/link/nested/wt/gone/deep"), s("canonicalize", "{ROOT}/link/gone/../x"), s("canonicalize", "{ROOT}/link/dangling/child"),
		s("canonicalize", "{ROOT}/loop/x"), s("canonicalize", "{ROOT}/loop"), s("canonicalize", "{ROOT}/file/x"), s("canonicalize", "~/link/nested"), s("canonicalize", ""), s("canonicalize", "."), s("canonicalize", "/"),
		s("canonicalize", "{ROOT}/link/"), s("canonicalize", "{ROOT}//link//nested/./wt/.."))

	layout := func(name, script, cwd string) {
		add("a checkout read from its files: "+name, s("$", "cfg() { w \"$1/config\" '[core]\\n bare = false\\n'; }; "+script+"; mkdir -p "+cwd), s("env", "PATH", "{ROOT}/none"),
			s("branchInfo", "{ROOT}/"+cwd), s("root", "{ROOT}/"+cwd), s("traits", "{ROOT}/"+cwd), s("mainRepo", "{ROOT}/"+cwd), s("repoWorktrees", "{ROOT}/"+cwd))
	}
	const a40, b64 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
	layout("a branch", "cfg r/.git; w r/.git/HEAD 'ref: refs/heads/topic/nested\\n'; w r/AGENTS.md x", "r/src/deep")
	layout("the nearest repository", "cfg r/.git; w r/.git/HEAD 'ref: refs/heads/outer\\n'; cfg r/inner/.git; w r/inner/.git/HEAD 'ref: refs/heads/inner\\n'", "r/inner")
	layout("a commit", "cfg r/.git; w r/.git/HEAD "+a40, "r")
	layout("a long commit", "cfg r/.git; w r/.git/HEAD "+b64, "r")
	layout("a linked worktree", "cfg main/.git; w wt/.git \"gitdir: $ROOT/main/.git/worktrees/wt\\n\"; w main/.git/worktrees/wt/HEAD 'ref: refs/heads/topic\\n'; w main/.git/worktrees/wt/commondir '../..\\n'; w main/.git/worktrees/wt/gitdir \"$ROOT/wt/.git\\n\"; w wt/CLAUDE.md x", "wt/sub")
	layout("a linked worktree by a relative path", "cfg main/.git; w wt/.git 'gitdir: ../main/.git/worktrees/wt\\n'; w main/.git/worktrees/wt/HEAD 'ref: refs/heads/topic\\n'; w main/.git/worktrees/wt/commondir '../..\\n'", "wt")
	layout("a submodule", "cfg r/.git/modules/sub; w r/sub/.git 'gitdir: ../.git/modules/sub\\n'; w r/.git/modules/sub/HEAD 'ref: refs/heads/module\\n'", "r/sub")
	layout("the stub of a reftable", "cfg r/.git; w r/.git/HEAD 'ref: refs/heads/.invalid\\n'", "r")
	layout("a reftable", "cfg r/.git; w r/.git/HEAD "+a40+"; w r/.git/reftable/tables.list ''", "r")
	layout("an included configuration", "w r/.git/config '[core]\\nbare = no\\n[include]\\npath = x\\n'; w r/.git/HEAD "+a40, "r")
	layout("a configuration in other words", "w r/.git/config '[remote \"x\"]\\n bare = true\\n[CORE]\\n\\tBare = OFF\\n'; w r/.git/HEAD "+a40, "r")
	layout("a bare setting without a value", "w r/.git/config '[core]\\n bare\\n'; w r/.git/HEAD "+a40, "r")
	layout("its own worktree setting", "w r/.git/config '[core]\\n bare = 0\\n worktree = ..\\n'; w r/.git/HEAD "+a40, "r")
	layout("another worktree setting", "w r/.git/config '[core]\\n bare = 0\\n worktree = ../..\\n'; w r/.git/HEAD "+a40, "r")
	layout("a pointer to nothing", "w r/.git 'gitdir: \\n'", "r")
	layout("a pointer to a missing folder", "w r/.git 'gitdir: gone\\n'", "r")
	layout("no repository", "true", "r")

	parity := func(name, script, dir string, before ...[]string) {
		steps := append([][]string{s("$", "repo repo; "+script)}, before...)
		add("a checkout as git sees it: "+name, append(steps, s("branchInfo", "{ROOT}/"+dir), s("repoRoot", "{ROOT}/"+dir), s("picker", "{ROOT}/"+dir), s("top", "{ROOT}/"+dir), s("resolveMain", "{ROOT}/"+dir), s("traits", "{ROOT}/"+dir), s("origin", "{ROOT}/"+dir))...)
	}
	parity("plain", "git -C repo remote add origin git@github.com:O/N.git", "repo")
	parity("unborn", "git -C repo checkout -q --orphan unborn", "repo")
	parity("a redirected folder", "git init -q -b inner repo/inner", "repo/inner", s("env", "GIT_DIR", "{ROOT}/repo/.git"))
	parity("a setting in the environment", "true", "repo", s("env", "GIT_CONFIG_COUNT", "1"), s("env", "GIT_CONFIG_KEY_0", "core.bare"), s("env", "GIT_CONFIG_VALUE_0", "true"))
	parity("a ceiling", "mkdir -p repo/src/deep", "repo/src/deep", s("env", "GIT_CEILING_DIRECTORIES", "{ROOT}/repo/src"))
	parity("a folder in it", "mkdir repo/src", "repo/src")
	parity("a linked worktree", "git -C repo worktree add -q -b topic ../wt", "wt")
	parity("a linked worktree with a setting in the environment", "git -C repo worktree add -q -b topic ../wt", "wt", s("env", "GIT_CONFIG_PARAMETERS", "'a.b=c'"))
	parity("a linked HEAD", "rm repo/.git/HEAD; ln -s refs/heads/main repo/.git/HEAD", "repo")
	parity("detached", "git -C repo checkout -q --detach", "repo")
	parity("a separate folder", "mkdir repo/.git/modules; git init -q --separate-git-dir \"$ROOT/repo/.git/modules/sub\" separate", "separate")
	parity("another worktree setting", "mkdir other; git -C repo config core.worktree \"$ROOT/other\"", "repo")
	parity("a bare setting of the worktree", "git -C repo config extensions.worktreeConfig true; git -C repo config --worktree core.bare true", "repo")
	parity("bare in .git", "rm -rf repo/.git; git init -q --bare repo/.git", "repo")
	parity("bare", "git init -q --bare bare", "bare")
	parity("the folder of git", "true", "repo/.git/objects")
	parity("a bare one in it", "git init -q --bare repo/bare", "repo/bare")
	parity("nothing", "true", "")
	parity("no HEAD", "rm repo/.git/HEAD", "repo")
	parity("an unknown HEAD", "w repo/.git/HEAD 'unknown\\n'", "repo")
	parity("a missing folder", "true", "gone")
	parity("a link to it", "ln -s repo link", "link")

	add("branches",
		s("$", "git init -q --bare origin.git; repo r; git -C r remote add origin ../origin.git; git -C r remote add up ../origin.git; git -C r push -q origin main; git -C r branch keep; git -C r checkout -q -b ahead; git -C r commit -q --allow-empty -m more; git -C r push -q origin ahead; git -C r checkout -q main"),
		s("createBranch", "{ROOT}/r", "topic"), s("!createBranch", "{ROOT}/r", "topic"), s("switchBranch", "{ROOT}/r", "topic"), s("!switchBranch", "{ROOT}/r", "nope"), s("currentBranch", "{ROOT}/r"), s("checkedOutBranch", "{ROOT}/r"),
		s("deleteBranch", "{ROOT}/r", "keep", ""), s("!deleteBranch", "{ROOT}/r", "ahead", "safe"), s("deleteBranch", "{ROOT}/r", "ahead", "force"), s("listRemotes", "{ROOT}/r"),
		s("refExists", "{ROOT}/r", "main"), s("refExists", "{ROOT}/r", "nope"), s("refExists", "{ROOT}/r", "HEAD^{tree}"), s("refExists", "{ROOT}/gone", "main"), s("branchCommit", "{ROOT}/r", "main"), s("branchCommit", "{ROOT}/r", "nope"), s("branchCommit", "{ROOT}/r", "HEAD"), s("!branchCommit", "{ROOT}", "main"), s("headInfo", "{ROOT}/r"), s("headInfo", "{ROOT}"),
		s("defaultBranch", "{ROOT}/r"), s("$", "git -C r symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/ahead"), s("defaultBranch", "{ROOT}/r"),
		s("$", "git -C r config attn.baseBranch trunk"), s("defaultBranch", "{ROOT}/r"), s("$", "git init -q -b master m; git -C m commit -q --allow-empty -m x; git init -q -b other o"), s("defaultBranch", "{ROOT}/m"), s("defaultBranch", "{ROOT}/o"),
		s("fetchBranch", "{ROOT}/r", "origin", "main"), s("!fetchBranch", "{ROOT}/r", "origin", "nope"), s("!fetchBranch", "{ROOT}/r", "nowhere", "main"), s("fetchRemotes", "{ROOT}/r"), s("$", "git -C r branch -r"),
		s("$", "git -C r checkout -q --detach"), s("currentBranch", "{ROOT}/r"), s("checkedOutBranch", "{ROOT}/r"), s("!checkedOutBranch", "{ROOT}"), s("currentBranch", "{ROOT}/o"), s("!currentBranch", "{ROOT}"),
		s("lastCommit", "{ROOT}/r"), s("!lastCommit", "{ROOT}/o"), s("headCommit", "{ROOT}/r"), s("!headCommit", "{ROOT}/o"))

	add("a pull request's commit",
		s("$", "git init -q --bare origin.git; repo r; git -C r push -q ../origin.git main; git -C r checkout -q -b pr; git -C r commit -q --allow-empty -m pr; git -C r push -q ../origin.git pr:refs/pull/7/head; git clone -q --single-branch -b main origin.git c; git -C c remote add web https://example.test/o/n; git -C c remote add plain http://example.test/o/n"),
		s("=", "PR", "git -C r rev-parse pr"), s("pullRevision", "{ROOT}/c", "web", "7", "{PR}", ""), s("pullRevision", "{ROOT}/c", "plain", "7", "{PR}", "secret"), s("!pullRevision", "{ROOT}/c", "origin", "8", "{PR}", "secret"), s("pullRevision", "{ROOT}/c", "none", "7", "{PR}", "secret"),
		s("pullRevision", "{ROOT}/c", "origin", "7", a40, "secret"), s("pullRevision", "{ROOT}/c", "origin", "7", "{PR}", ""), s("pullRevision", "{ROOT}/c", "web", "7", "{PR}", ""))

	add("work that changed",
		s("$", "repo r; w r/a.txt 'a\n'; w r/old.txt 'one\ntwo\nthree\nfour\n'; w r/sub/s.txt s; w r/gone.txt g; git -C r add .; git -C r commit -qm files"), s("=", "BASE", "git -C r rev-parse HEAD"),
		s("changedWork", "{ROOT}/r"), s("changesSince", "{ROOT}/r", ""), s("dirtyCount", "{ROOT}/r"), s("isClean", "{ROOT}/r"), s("unsaved", "{ROOT}/r"),
		s("$", "w r/a.txt 'changed\n'; git -C r mv old.txt new.txt; rm r/gone.txt; w r/sub/é.txt 'new'; w 'r/two words/x' ''; (umask 0; ln -s a.txt r/link); chmod 600 r/sub/é.txt; old r/a.txt r/sub r/new.txt r/link 'r/two words'"),
		s("changedWork", "{ROOT}/r"), s("changesSince", "{ROOT}/r", ""), s("changesSince", "{ROOT}/r/sub", "{BASE}"), s("dirtyCount", "{ROOT}/r"), s("isClean", "{ROOT}/r"), s("unsaved", "{ROOT}/r"),
		s("$", "git -C r add -A; git -C r commit -qm more; w r/sub/s.txt again"), s("changesSince", "{ROOT}/r", "{BASE}"), s("changesSince", "{ROOT}/r/sub", "{BASE}"), s("!changesSince", "{ROOT}/r", "nope"), s("changesSince", "{ROOT}/r", "HEAD"),
		s("!changedWork", "{ROOT}"), s("!changesSince", "{ROOT}", ""), s("treeChanges", "{ROOT}/r", "{BASE}", "HEAD"), s("newest", "{ROOT}/gone"))

	add("clones",
		s("$", "repo src; w src/f x; git -C src add .; git -C src commit -qm f; mkdir taken"),
		s("clone", "{ROOT}/src", "{ROOT}/deep/er/copy"), s("clone", "{ROOT}/src", "{ROOT}/taken"), s("!clone", "{ROOT}/nowhere", "{ROOT}/x"), s("clone", "file://{ROOT}/src", "~/home-copy"), s("clone", "{ROOT}/src", "{ROOT}/src/f/x"),
		s("ensureRepo", "{ROOT}/src", "{ROOT}/deep/er/copy"), s("ensureRepo", "{ROOT}/other", "{ROOT}/deep/er/copy"), s("ensureRepo", "{ROOT}/src", "{ROOT}/fresh"), s("cloneShallow", "file://{ROOT}/src", "{ROOT}/shallow"), s("$", "git -C shallow rev-list --count HEAD"),
		s("!cloneShallow", "{ROOT}/nowhere", "{ROOT}/y"))

	add("managed clones",
		s("$", "git init -q --bare remote/owner/repo; repo r; git -C r push -q ../remote/owner/repo main; git config --global \"url.file://$ROOT/remote/.insteadOf\" https://example.test/; w evidence/mark keep; w file x; mkdir real; ln -s real linked"),
		s("managedClone", "https://example.test/owner/repo", "{ROOT}/linked/cache/one", "example.test/owner/repo", ""), s("managedClone", "https://example.test/owner/repo", "{ROOT}/linked/cache/one", "Example.test/owner/repo", "AUTHORIZATION: basic x"),
		s("managedClone", "https://example.test/owner/repo", "{ROOT}/linked/cache/one", "example.test/owner/repo", ""), s("managedClone", "https://example.test/owner/repo", "{ROOT}/linked/cache/one", "example.test/owner/other", ""),
		s("$", "ls -a real/cache; git -C real/cache/one config repack.writeBitmaps; ls real/cache/one/.git/objects/pack | sed 's/.*[.]//' | sort"),
		s("managedClone", "https://example.test/owner/repo", "{ROOT}/evidence", "example.test/owner/repo", "x"), s("managedClone", "https://example.test/owner/repo", "{ROOT}/file", "example.test/owner/repo", "x"), s("managedClone", "https://example.test/owner/repo", "{ROOT}/file/x", "example.test/owner/repo", "x"),
		s("managedClone", "http://example.test/owner/repo", "{ROOT}/plain", "example.test/owner/repo", "x"), s("managedClone", "https://example.test/owner/repo", "{ROOT}/wrong", "example.test/owner/else", "x"), s("$", "ls -a wrong 2>/dev/null || echo none; ls -a | grep clone || true"),
		s("personalClone", "https://example.test/owner/repo", "{ROOT}/mine", "example.test/owner/repo"), s("$", "git -C mine config repack.writeBitmaps || echo unset"), s("!personalClone", "https://example.test/owner/none", "{ROOT}/none", "example.test/owner/none"),
		s("validate", "{ROOT}/mine", "example.test/owner/repo"), s("cloneOrigin", "{ROOT}/mine", "example.test/owner/repo"), s("$", "mkdir mine/sub; git -C mine worktree add -q -b w ../mine-w"), s("validate", "{ROOT}/mine/sub", "example.test/owner/repo"), s("validate", "{ROOT}/mine-w", "example.test/owner/repo"),
		s("validate", "{ROOT}/r", "example.test/owner/repo"), s("originIdentity", "{ROOT}/mine"), s("originIdentity", "{ROOT}/r"), s("origin", "{ROOT}/mine"), s("origin", "{ROOT}/r"), s("publish", "{ROOT}/mine", "{ROOT}/linked/moved", "example.test/owner/repo"), s("$", "mkdir empty"), s("publish", "{ROOT}/linked/moved", "{ROOT}/evidence", "example.test/owner/repo"), s("publish", "{ROOT}/linked/moved", "{ROOT}/empty", "example.test/owner/repo"),
		s("$", "git -C linked/moved config --add remote.origin.url https://example.test/second/one"), s("originIdentity", "{ROOT}/linked/moved"))

	add("changes that landed",
		s("$", "repo r; w r/f '1\n'; git -C r add .; git -C r commit -qm f; git -C r checkout -qb squashed; w r/a a; git -C r add .; git -C r commit -qm a; w r/b b; git -C r add .; git -C r commit -qm b; git -C r checkout -qb rebased main; w r/c c; git -C r add .; git -C r commit -qm c; git -C r checkout -qb open main; w r/d d; git -C r add .; git -C r commit -qm d; git -C r checkout -qb merged main; git -C r merge -q --no-ff -m m rebased; git -C r checkout -q main; w r/z z; git -C r add .; git -C r commit -qm z; git -C r merge -q --squash squashed; git -C r commit -qm 'all of it'; git -C r cherry-pick rebased >/dev/null; git -C r branch even main"),
		s("landed", "{ROOT}/r", "main", "squashed"), s("landed", "{ROOT}/r", "main", "rebased"), s("landed", "{ROOT}/r", "main", "open"), s("landed", "{ROOT}/r", "main", "merged"), s("landed", "{ROOT}/r", "main", "even"), s("!landed", "{ROOT}/r", "main", "nope"),
		s("$", "git -C r checkout -q --orphan alone; git -C r commit -qm alone"), s("landed", "{ROOT}/r", "main", "alone"), s("=", "LONE", "git -C r commit-tree 'HEAD^{tree}' -m lone"), s("onSomeBranch", "{ROOT}/r", "{LONE}"), s("onSomeBranch", "{ROOT}/r", "main~2"), s("!onSomeBranch", "{ROOT}/r", "nope"),
		s("isAncestor", "{ROOT}/r", "main~1", "main"), s("isAncestor", "{ROOT}/r", "main", "main~1"), s("isAncestor", "{ROOT}/r", "", "main"), s("!isAncestor", "{ROOT}/r", "nope", "main"), s("ahead", "{ROOT}/r", "main", "squashed"), s("ahead", "{ROOT}/r", "squashed", "main"), s("!ahead", "{ROOT}/r", "nope", "main"),
		s("treeHashes", "{ROOT}/r", "main"), s("treeHash", "{ROOT}/r", "main"), s("!treeHash", "{ROOT}/r", "nope"))

	add("a repository inside another", s("$", "repo r; w r/a 1; repo r/nested; w r/nested/x 1"), s("changesSince", "{ROOT}/r", ""), s("isClean", "{ROOT}/r"))

	add("stashes", s("$", "repo r; w r/f 1; git -C r add .; git -C r commit -qm f; w r/f 2; git -C r stash -q; w r/f 3; git -C r stash push -q -m named; git -C r checkout -qb topic/x; w r/f 4; git -C r stash -q; git -C r checkout -q --detach; w r/f 5; git -C r stash -q; repo e"), s("stashCounts", "{ROOT}/r"), s("stashCounts", "{ROOT}/e"), s("!stashCounts", "{ROOT}"))

	add("ignored entries",
		s("$", `repo r
tag='Signature: 8a477f597d28d172789f06886806bc55\n'
w r/.gitignore 'target/\nnode_modules\n.venv/\n.env\n.DS_Store\n__pycache__/\nbazel-*\nempty/\nscratch/\nnotes.md\n'
w r/crate/Cargo.toml x; w r/crate/target/CACHEDIR.TAG "$tag"; w r/crate/target/debug/app b
w r/plain/Cargo.toml x; w r/plain/target/notes n
w r/web/package.json x; w r/web/node_modules/.modules.yaml x
w r/bare/node_modules/.modules.yaml x
w r/pnpm/pnpm-workspace.yaml x; w r/pnpm/node_modules/.modules.yaml x; w r/pnpm/package.json x; w r/pnpm/a/b/package.json x; w r/pnpm/a/b/node_modules/x x
w r/py/uv.lock x; w r/py/.venv/pyvenv.cfg x; w r/py/__pycache__/a.pyc x; w r/py2/__pycache__/a.pyc x; w r/py2/__pycache__/note x
w r/.env x; w r/.DS_Store x; mkdir -p r/empty r/scratch; w r/scratch/target/CACHEDIR.TAG "$tag"; w r/bz/WORKSPACE x; ln -s /tmp r/bz/bazel-bin; ln -s /tmp r/bazel-out
w r/link/package.json x; ln -s /tmp r/link/node_modules; w r/notes.md mine; w copy/notes.md mine; w copy/other.md other
git -C r add .; git -C r commit -qm all`),
		s("ignored", "{ROOT}/r"), s("unsaved", "{ROOT}/r"),
		s("sortIgnored", "{ROOT}/r", "notes.md={ROOT}/copy/notes.md", "", "notes.md", ".env"), s("sortIgnored", "{ROOT}/r", "notes.md={ROOT}/copy/other.md,.env={ROOT}/r/.env", "scratch", "notes.md", ".env", "scratch/", "../x", ".", ""),
		s("sortIgnored", "{ROOT}/r", "", "", "crate/target/debug/", "web/package.json", "web/node_modules/", "gone"), s("sortIgnored", "{ROOT}/r", "./notes.md={ROOT}/copy/notes.md", "", "notes.md"),
		s("sameBytes", "{ROOT}/r/notes.md", "{ROOT}/copy/notes.md", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/notes.md", "{ROOT}/copy/other.md", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/notes.md", "copy/notes.md", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/notes.md", "{ROOT}/r/.env", "{ROOT}/r"),
		s("sameBytes", "{ROOT}/r/gone", "{ROOT}/copy/notes.md", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/notes.md", "{ROOT}/copy/gone", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/bz/bazel-bin", "{ROOT}/copy", "{ROOT}/r"), s("sameBytes", "{ROOT}/r/bz/bazel-bin", "{ROOT}/copy/notes.md", "{ROOT}/r"),
		s("fileSum", "{ROOT}/r/notes.md"), s("fileSum", "{ROOT}/r"), s("fileSum", "{ROOT}/gone"))

	add("finding a repository's folder",
		s("$", "repo p/shop; repo q/a/shop; git -C q/a/shop remote add origin https://github.com/a/shop.git; repo q/b/shop; git -C q/b/shop remote add origin https://github.com/b/else.git; repo q/c/shop; repo two/a/x; git -C two/a/x remote add origin git@h:o/x; repo two/b/x; git -C two/b/x remote add origin git@h:o/x.git; repo no/a/x; repo no/b/x; repo bad/a/x; git -C bad/a/x remote add origin git@h:o/y; repo one/a/x; w two/file x"),
		s("resolveRepo", "{ROOT}/p/shop"), s("resolveRepo", "{ROOT}/q/shop"), s("resolveRepo", "{ROOT}/two/x"), s("resolveRepo", "{ROOT}/no/x"), s("resolveRepo", "{ROOT}/bad/x"), s("resolveRepo", "{ROOT}/one/x"), s("resolveRepo", "{ROOT}/one/y"), s("resolveRepo", "{ROOT}/gone/x"), s("resolveRepo", "~/p/shop"), s("resolveRepo", "/"),
		s("resolveMain", "{ROOT}/q/shop"), s("resolveMain", "{ROOT}/one/y/"), s("listRemotes", "{ROOT}/one/y"), s("fetchRemotes", "{ROOT}/one/y"))

	rescan := func(name, change string, between ...[]string) {
		steps := [][]string{s("$", `clone() { repo "$1"; git -C "$1" remote add origin "https://github.com/$2.git"; }
clone code/owner/shop owner/shop; git -C code/owner/shop remote add up git@h:up/shop; git -C code/owner/shop worktree add -q -b side ../shop--main; clone app owner/app; clone code/node_modules/x o/x; clone code/.hidden/x o/x; clone code/1/2/3/4/5 o/deep
w code/odd/.git 'gitdir: nowhere\n'; w code/2/.git/config '[remote "a"]\nurl=1\nurl=2\n[remote "origin"]\n  url  =  x  \n[core]\nurl=3\n'`),
			s("scan", "{ROOT}/code=4", "{ROOT}/app=0"), s("$", "old code app")}
		steps = append(steps, between...)
		add("clones on disk: "+name, append(steps, s("$", `clone() { repo "$1"; git -C "$1" remote add origin "https://github.com/$2.git"; }; `+change), s("scan", "{ROOT}/code=4", "{ROOT}/app=0"), s("freshScan", "{ROOT}/code=4", "{ROOT}/app=0"))...)
	}
	rescan("nothing changed", "true")
	rescan("one added", "clone code/owner/new owner/new")
	rescan("one added deep in new folders", "clone code/a/b/c/deep o/deep")
	rescan("one removed", "rm -rf code/owner/shop")
	rescan("a folder renamed", "mv code/owner code/renamed")
	rescan("another origin", "git -C code/owner/shop remote set-url origin git@codeberg.org:owner/shop.git")
	rescan("another branch", "git -C code/owner/shop checkout -q -b fix; git -C code/owner/shop--main checkout -q --detach")
	rescan("a worktree added", "git -C code/owner/shop worktree add -q -b wt ../shop--wt")
	rescan("one removed and cloned again", "clone app owner/again", s("$", "rm -rf app"), s("scan", "{ROOT}/code=4", "{ROOT}/app=0"))
	add("clones on disk: other roots", s("$", "repo a/x; repo a/b/x; git -C a/x remote add origin o"), s("scan", "{ROOT}/a=0"), s("scan", "{ROOT}/a/=1"), s("scan", "{ROOT}/a=2", "{ROOT}/a/b=1", "{ROOT}/a=2"), s("scan"), s("scan", "{ROOT}/gone=3"), s("readOrigin", "{ROOT}/a/x"), s("readOrigin", "{ROOT}/a"))

	add("searches",
		s("$", "repo r; w r/a.txt 'One\ntwo one\nthree\none\n'; w r/b/c.md 'one here\r\n'; w r/b/bin 'one\\000'; w r/.gitignore 'skip\n'; w r/skip one; git -C r add .; git -C r commit -qm f; w r/new.txt 'a line that is long enough to be cut around the one match that it has in it\n'; w 'r/é \"q\".txt' 'ONE\n'"),
		s("listFiles", "{ROOT}/r"), s("listFiles", "{ROOT}/r/b"), s("listMatching", "{ROOT}/r", "*.txt"), s("listMatching", "{ROOT}/r", "**/*.md", "a*"), s("listMatching", "{ROOT}/r", "none"), s("listFiles", "{ROOT}/gone"),
		s("grep", "{ROOT}/r", "one", "10", "100", "200"), s("grep", "{ROOT}/r", "one", "1", "100", "20"), s("grep", "{ROOT}/r", "one", "10", "2", "200"), s("grep", "{ROOT}/r", "one", "2", "4", "200"), s("grep", "{ROOT}/r", "nothing", "1", "1", "1"), s("grep", "{ROOT}/r", "a.t", "1", "1", "1"), s("grep", "{ROOT}/r/b", "one", "9", "9", "99"), s("grep", "{ROOT}/r", "-x", "1", "1", "1"), s("grep", "{ROOT}/r", "É", "1", "1", "1"))
	add("a search that is left early", s("$", "repo r; i=0; while [ $i -lt 3000 ]; do echo \"one $i xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"; i=$((i+1)); done > r/many; cp r/many r/more"), s("grep", "{ROOT}/r", "one", "5000", "3", "9"), s("grep", "{ROOT}/r", "one", "2", "100", "9"))

	add("snapshots",
		s("$", "fixture; w wt/a/text.txt 'one\ntwo\nedited\n'; git -C wt mv b/keep.txt b/moved.txt; rm wt/web/page.html; w wt/big/1 11111; w wt/big/2/3 22222; w wt/small/x y; w wt/huge.bin 0123456789; w wt/ok.txt ok; w 'wt/od[d]' o"),
		s("snapshot", "{ROOT}/wt", "refs/attn/s1", "first", "10", "1000", "1000"), s("snapshot", "{ROOT}/wt", "refs/attn/s2", "second", "1", "9", "9"), s("snapshot", "{ROOT}/wt", "refs/attn/s3", "third", "10", "7", "100"), s("$", "git -C main log --format='%s|%an|%ce|%P' refs/attn/s1 -1; git -C main ls-tree -r refs/attn/s2; git -C wt status --porcelain"),
		s("worktreeChanges", "{ROOT}/wt", "HEAD", "10", "1000", "1000"), s("worktreeChanges", "{ROOT}/wt", "HEAD", "1", "9", "9"), s("treeChanges", "{ROOT}/wt", "HEAD", "refs/attn/s1"), s("treeChanges", "{ROOT}/wt", "refs/attn/s1", "refs/attn/s2"), s("!treeChanges", "{ROOT}/wt", "HEAD", "nope"),
		s("blobs", "{ROOT}/wt", "HEAD:a/text.txt", "HEAD:gone", "HEAD:a", "HEAD:web/page.html", "refs/attn/s1:ok.txt", "HEAD:a/link", "HEAD:a b"), s("blobs", "{ROOT}/wt"), s("resolveCommit", "{ROOT}/wt", "HEAD"), s("resolveCommit", "{ROOT}/wt", "nope"), s("resolveCommit", "{ROOT}/wt", "--all"), s("resolveCommit", "{ROOT}/gone", "HEAD"),
		s("updateRef", "{ROOT}/wt", "refs/attn/s4", "HEAD"), s("updateRef", "{ROOT}/wt", "refs/attn/s4", "nope"), s("refCommit", "{ROOT}/wt", "refs/attn/s4"), s("refCommit", "{ROOT}/wt", "refs/attn/none"))
	add("a snapshot before the first commit", s("$", "git init -q r; w r/f x"), s("snapshot", "{ROOT}/r", "refs/attn/s", "m", "9", "9", "9"), s("$", "git -C r log --format='%s|%P' refs/attn/s"), s("blobs", "{ROOT}/r", "refs/attn/s:f"), s("snapshot", "{ROOT}", "refs/attn/s", "m", "9", "9", "9"))

	add("worktrees",
		s("$", "repo r; git -C r branch side; git init -q --bare origin.git; git -C r push -q ../origin.git main:far/off; git -C r remote add origin ../origin.git; git -C r fetch -q origin"),
		s("fromPoint", "{ROOT}/r", "one", "{ROOT}/w1", ""), s("fromPoint", "{ROOT}/r", "two", "{ROOT}/w2", "HEAD"), s("!fromPoint", "{ROOT}/r", "one", "{ROOT}/w3", ""), s("fromBranch", "{ROOT}/r", "side", "{ROOT}/w3"), s("fromRemote", "{ROOT}/r", "origin/far/off", "{ROOT}/w4"), s("!fromRemote", "{ROOT}/r", "origin/none", "{ROOT}/w5"),
		s("$", "git -C r worktree add -q --detach ../w5; git -C r worktree lock --reason 'on a disk' ../w5; git -C r worktree lock ../w4; rm -rf w2"), s("states", "{ROOT}/r"), s("worktrees", "{ROOT}/w1"), s("liveWorktrees", "{ROOT}/r"), s("repoWorktrees", "{ROOT}/w1"), s("repoWorktrees", "{ROOT}/r"), s("repoWorktrees", "{ROOT}"), s("mainRepo", "{ROOT}/w1"), s("mainRepo", "{ROOT}/r"),
		s("forget", "{ROOT}/r", "{ROOT}/w1"), s("forget", "{ROOT}/r", "{ROOT}/w2"), s("forget", "{ROOT}/r", "{ROOT}/w2"), s("$", "w w1/new x; rm -rf w3"), s("!deleteWorktree", "{ROOT}/r", "{ROOT}/w1", ""), s("deleteWorktree", "{ROOT}/r", "{ROOT}/w1", "force"), s("deleteWorktree", "{ROOT}/r", "{ROOT}/w3", ""), s("prune", "{ROOT}/r"), s("liveWorktrees", "{ROOT}/r"), s("!prune", "{ROOT}"), s("states", "{ROOT}"),
		s("$", "git -C r worktree add -q --no-checkout -b late ../w6"), s("finish", "{ROOT}/w6"), s("isClean", "{ROOT}/w6"), s("resolveMain", "{ROOT}/w6"), s("!isClean", "{ROOT}"))

	add("a session's worktree",
		s("$", "repo r; git -C r commit -q --allow-empty -m two; ln -s r link; w file x; repo other"), s("=", "HEAD", "git -C r rev-parse HEAD"),
		s("detached", "{ROOT}/link", "{ROOT}/deep/d", "{HEAD}", ""), s("detached", "{ROOT}/r", "{ROOT}/deep/d", "{HEAD}", ""), s("detached", "{ROOT}/r", "{ROOT}/deep/d", "0000", ""), s("$", "w deep/d/evidence keep"), s("detached", "{ROOT}/r", "{ROOT}/deep/d", "{HEAD}", ""), s("session", "{ROOT}/r", "{ROOT}/deep/d", "0000", "", "persisted"), s("session", "{ROOT}/r", "{ROOT}/deep/d", "{HEAD}", "", ""),
		s("$", "git -C r worktree add -q -b attached ../at"), s("detached", "{ROOT}/r", "{ROOT}/at", "{HEAD}", ""), s("detached", "{ROOT}/r", "{ROOT}/other", "{HEAD}", ""), s("detached", "{ROOT}/r", "{ROOT}/file", "{HEAD}", ""), s("!detached", "{ROOT}/r", "{ROOT}/bad", "nope", ""), s("$", "rm -rf deep/d"), s("detached", "{ROOT}/r", "{ROOT}/deep/d", "{HEAD}", "secret"),
		s("$", "git -C r remote add origin http://example.test/o/n"), s("detached", "{ROOT}/r", "{ROOT}/e", "{HEAD}", "secret"), s("detached", "{ROOT}/r", "{ROOT}/file/x", "{HEAD}", ""))

	add("a worktree's setup",
		s("$", "fixture; g=main/.git/worktrees/wt; w $g/MERGE_HEAD x; mkdir $g/rebase-merge; w $g/index.lock x; ln -s gone $g/HEAD.lock; touch -h -t 202401020000 $g/index.lock $g/HEAD.lock; old $g/index $g/HEAD $g/commondir"),
		s("setup", "{ROOT}/wt"), s("$", "rm main/.git/worktrees/wt/logs/HEAD main/.git/worktrees/wt/*.lock main/.git/worktrees/wt/MERGE_HEAD"), s("setup", "{ROOT}/wt"), s("$", "w main/.git/worktrees/wt/logs/HEAD 'a b name <e> 1600000000 +0100\tx\n\n'; touch -t 202001010000 main/.git/worktrees/wt/HEAD main/.git/worktrees/wt/index"), s("setup", "{ROOT}/wt"), s("!setup", "{ROOT}"),
		s("$", "old wt; touch -t 202401030000 wt/a/link; mkdir -p wt/node_modules empty/target; touch wt/node_modules/x empty/target/x; old empty"), s("newest", "{ROOT}/wt"), s("newest", "{ROOT}/empty"), s("newest", "{ROOT}/wt/node_modules/none"), s("newest", "{ROOT}/wt/a/bin.dat"))

	const saveRef = "refs/attn/worktrees/g1"
	save := s("save", "{ROOT}/wt", saveRef, "")
	look := s("$", "observe wt")
	gone := s("$", "ls -a; git -C main worktree list | wc -l | tr -d ' '; git -C main gc -q --prune=now; git -C main for-each-ref --format='%(refname)'")
	roundTrip := func(name, cwd, prepare string) {
		add("a saved checkout: "+name, s("$", "fixture; "+prepare), look, s("save", "{ROOT}/wt", saveRef, cwd), s("matches", "{ROOT}/main", ""), s("loss", "{ROOT}/main"), s("remove"), gone, s("remove"), s("restore", "{ROOT}/main"), look, s("matches", "{ROOT}/main", "ignored"), s("release", "{ROOT}/main"), s("release", "{ROOT}/main"), s("refCommit", "{ROOT}/main", saveRef), s("restore", "{ROOT}/main"), s("loss", "{ROOT}/main"))
	}
	roundTrip("clean", "", "true")
	roundTrip("staged in part", "", "w wt/a/text.txt 'one\nstaged\n'; git -C wt add a/text.txt; w wt/a/text.txt 'one\nstaged\nthen edited\n'; git -C wt rm -q b/keep.txt; rm wt/web/page.html")
	roundTrip("binary, links, modes and new files", "web/empty", "w wt/a/bin.dat '\\000\\002\\376 changed\\000'; chmod 644 wt/a/tool.sh; rm wt/a/link; ln -s ../b/keep.txt wt/a/link; w wt/notes/deep/new.bin '\\000new\\377'; ln -s ../a/text.txt wt/notes/alias; mkdir -p wt/web/empty; w 'wt/web/q\"é.txt' q")
	roundTrip("a folder that is used", "web", "true")
	roundTrip("a branch named like a tag", "", "git -C main tag feature main; w wt/a/text.txt 'edit\n'")
	roundTrip("a sparse selection", "", "git -C wt sparse-checkout set --no-cone /a/ /web/; w wt/a/text.txt 'sparse edit\n'")
	roundTrip("a sparse index", "", "git -C wt sparse-checkout init --cone --sparse-index; git -C wt sparse-checkout set a; w wt/a/text.txt 'edit\n'")
	roundTrip("a sparse index without a selection", "", "git -C main config index.sparse true; w wt/a/text.txt 'edit\n'")
	roundTrip("the main checkout has a setup", "", "git -C main config extensions.worktreeConfig true; git -C main config --worktree user.email m@example.com; git -C main sparse-checkout set a; w wt/a/text.txt 'edit\n'")
	roundTrip("permissions", "", "w wt/secret.txt s; w wt/group.txt g; chmod 600 wt/secret.txt; chmod 664 wt/group.txt; chmod 640 wt/a/text.txt; chmod 700 wt/a/tool.sh")
	roundTrip("a folder that became a link", "", "w elsewhere/keep.txt 'outside\n'; rm -rf wt/b; ln -s ../elsewhere wt/b")
	roundTrip("detached with commits of its own", "", "git -C wt checkout -q --detach; git -C wt commit -q --allow-empty -m 'only here'; w wt/x x")
	roundTrip("relative registration", "", "git -C main worktree remove --force ../wt; git -C main worktree add -q --relative-paths ../wt feature; w wt/a/text.txt 'edit\n'")
	roundTrip("changes that a commit would lose", "", "w wt/added.txt 'added then removed\n'; git -C wt add added.txt; rm wt/added.txt; w wt/a/text.txt 'changed then removed\n'; git -C wt add a/text.txt; rm wt/a/text.txt; git -C wt rm -q --cached b/keep.txt")
	roundTrip("a large file", "", "i=0; while [ $i -lt 40 ]; do head -c 65536 /dev/zero; echo $i; i=$((i+1)); done > wt/large; : > wt/nothing")
	roundTrip("leftovers of a rebase", "", "git -C wt rev-parse HEAD > main/.git/worktrees/wt/REBASE_HEAD; w main/.git/worktrees/wt/fsmonitor--daemon/x y")
	roundTrip("commits that were pruned", "", "printf '%s %s t <t> 1700000000 +0000\\tx\\n' 1111111111111111111111111111111111111111 $(git -C wt rev-parse HEAD) >> main/.git/worktrees/wt/logs/HEAD; printf '%s %s t <t> 1700000000 +0000\\tx\\n' 2222222222222222222222222222222222222222 $(git -C wt rev-parse HEAD) >> main/.git/logs/HEAD")

	refused := func(name, prepare string) {
		add("a checkout that cannot be saved: "+name, s("$", "fixture; "+prepare), look, save, s("$", "observe wt; git -C main for-each-ref refs/attn"))
	}
	refused("intent to add", "w wt/planned.txt 'later\n'; git -C wt add -N planned.txt")
	refused("a ref of its own", "git -C wt update-ref refs/worktree/x HEAD")
	refused("assumed unchanged", "git -C wt update-index --assume-unchanged a/text.txt")
	refused("skipped without a selection", "git -C wt update-index --skip-worktree a/text.txt")
	refused("skipped but there", "git -C wt sparse-checkout set --no-cone /a/; w wt/b/keep.txt back")
	refused("a setting of its own", "git -C wt config extensions.worktreeConfig true; git -C wt config --worktree user.email me@example.com")
	refused("a commit only in its reflog", "git -C wt checkout -q --detach; git -C wt commit -q --allow-empty -m orphan; git -C wt checkout -q feature")
	refused("a conflict", "git -C main checkout -q -b other; w main/a/text.txt 'theirs\n'; git -C main commit -q -am theirs; w wt/a/text.txt 'ours\n'; git -C wt commit -q -am ours; git -C wt merge -q other >/dev/null || true")
	refused("a repository in it", "git init -q wt/vendor")
	refused("an invalid repository in it", "w wt/notes/draft.txt d; w wt/proj/.git/precious.txt 'my only copy\n'")
	refused("a broken pointer", "w wt/other/.git 'gitdir: /nonexistent\n'; w wt/other/src x")
	refused("many files that git does not see", "for i in 1 2 3 4 5 6 7; do w wt/p$i/.git/x x; done")
	refused("a submodule", "git -C wt update-index --add --cacheinfo 160000,$(git -C wt rev-parse HEAD),mod")
	refused("locked", "git -C main worktree lock ../wt")
	refused("names git cannot take", "w 'wt/\"quoted.txt' x; w \"wt/$(printf 'two\\nlines')\" x; mkfifo wt/pipe; w wt/sticky x; chmod 1644 wt/sticky")
	refused("other files of git", "w main/.git/worktrees/wt/info/exclude x; w main/.git/worktrees/wt/SOMETHING x; w main/.git/worktrees/wt/index.lock x; w main/.git/worktrees/wt/rebase-merge/head x")
	add("a file that cannot be read", s("$", "fixture; w wt/secret.txt x; chmod 0 wt/secret.txt"), save, s("$", "chmod 600 wt/secret.txt"))
	add("checkouts that are not worktrees", s("$", "fixture; git -C main update-ref refs/attn/taken HEAD; mkdir wt/sub"), s("save", "{ROOT}/main", saveRef, ""), s("!save", "{ROOT}/wt", "refs/attn/taken", ""), s("save", "{ROOT}/wt", saveRef, "../outside"), s("save", "{ROOT}/wt", saveRef, "/abs"), s("save", "{ROOT}/wt/sub", saveRef, ""), s("!save", "{ROOT}", saveRef, ""), s("remove"), s("release", "{ROOT}/main"))

	changed := func(name, before, change string) {
		add("a saved checkout that changed: "+name, s("$", "fixture; "+before), save, s("$", change), look, s("matches", "{ROOT}/main", ""), s("remove"), look, s("$", "ls -a"))
	}
	changed("a new file", "true", "w wt/late.txt late")
	changed("more text", "w wt/a/text.txt e", "echo more >> wt/a/text.txt")
	changed("a file removed", "w wt/a/text.txt e", "rm wt/b/keep.txt")
	changed("staged", "w wt/a/text.txt e", "git -C wt add a/text.txt")
	changed("ignored files", "true", "w wt/build/out.o obj; w main/.git/info/exclude 'build/\n'")
	changed("permissions", "w wt/a/text.txt e", "chmod 600 wt/a/text.txt")
	changed("another branch", "true", "git -C wt checkout -q -b elsewhere")
	changed("another selection", "git -C wt sparse-checkout set --no-cone /a/", "echo /web/ >> main/.git/worktrees/wt/info/sparse-checkout")
	add("a saved checkout that cannot be checked", s("$", "fixture; w wt/a/text.txt e"), save, s("$", "w \".wt.attn-removing-$(git -C main rev-parse "+saveRef+" | cut -c1-12)/x\" mine"), s("remove"), s("$", "rm -rf .wt.*; o=$(git -C wt hash-object --no-filters a/text.txt); rm -f main/.git/objects/$(echo $o | cut -c1-2)/$(echo $o | cut -c3-)"), s("remove"), s("restore", "{ROOT}/main"),
		s("$", "git -C main update-ref "+saveRef+" main"), s("remove"), s("release", "{ROOT}/main"), s("matches", "{ROOT}/main", ""), s("loss", "{ROOT}/main"), look, s("$", "rm -rf main"), s("loss", "{ROOT}/main"))
	add("a saved checkout of unfetched files", s("$", "fixture; git -C main config uploadpack.allowFilter true; git clone -q --filter=blob:none --no-checkout \"file://$ROOT/main\" clone; git -C clone worktree add -q --no-checkout -b sparse ../cw origin/main; git -C cw sparse-checkout set --no-cone /a/; git -C cw reset -q --hard; w cw/a/text.txt e"), s("$", "git -C clone rev-list --objects --missing=print origin/main | sort"),
		s("save", "{ROOT}/cw", saveRef, ""), s("remove"), s("restore", "{ROOT}/clone"), s("$", "observe cw; git -C clone rev-list --objects --missing=print origin/main | sort"))

	disposed := func(name, ignore, prepare string, before ...[]string) {
		steps := [][]string{s("$", "tag='Signature: 8a477f597d28d172789f06886806bc55\\n'; fixture; printf '"+ignore+"' > wt/.gitignore; git -C wt add .; git -C wt commit -qm ignore; "+prepare+"; git -C wt add -A; git -C wt commit -q --allow-empty -m all"), save}
		steps = append(steps, before...)
		add("a saved checkout with ignored files: "+name, append(steps, s("remove"), s("$", "ls -a; ls -a outside 2>/dev/null || true; if [ -e wt ]; then observe wt; fi"), s("restore", "{ROOT}/main"), look)...)
	}
	disposed("a build", "/target/\\n.DS_Store\\n", "w wt/target/CACHEDIR.TAG \"$tag\"; w wt/target/debug/app b; w wt/.DS_Store x")
	disposed("links", "node_modules\\n/bazel-*\\n", "w wt/package.json x; w wt/MODULE.bazel x; w outside/left-pad/index.js shared; ln -s \"$ROOT/outside\" wt/node_modules; ln -s \"$ROOT/outside\" wt/bazel-bin")
	disposed("a cache that ignores itself", "", "w wt/.ruff_cache/.gitignore '*\\n'; w wt/.ruff_cache/CACHEDIR.TAG \"$tag\"; w wt/.ruff_cache/0.1/2 x")
	disposed("a folder that nobody may read", "/target/\\n", "w wt/target/CACHEDIR.TAG \"$tag\"; mkdir wt/target/shut; chmod 0 wt/target/shut")
	add("a saved checkout with a build that cannot be removed", s("$", "tag='Signature: 8a477f597d28d172789f06886806bc55\n'; fixture; w wt/.gitignore '/target/\n'; w wt/target/CACHEDIR.TAG \"$tag\"; w wt/target/debug/kept/app b; w wt/target/debug/other x; w wt/target/more x; chmod 555 wt/target/debug/kept"),
		save, s("remove"), s("$", "ls -a; find wt/target | sort; chmod 755 wt/target/debug/kept"), s("remove"))
	disposed("a private file", ".env\\n", "w wt/.env TOKEN=only-copy")
	disposed("a private file that is vouched for", ".env\\n", "w wt/.env TOKEN=x; w outside/.env TOKEN=x", s("vouch", ".env={ROOT}/outside/.env"))
	disposed("a folder that is declared", "/out/\\n", "w wt/out/x x", s("declare", "out/"))
	disposed("build output among notes", "scratch/\\n", "w wt/scratch/target/CACHEDIR.TAG \"$tag\"; w wt/scratch/notes.md n")

	conflicted := func(name, change string) {
		add("a restore that is refused: "+name, s("$", "fixture; w wt/a/text.txt e"), save, s("remove"), s("$", change), s("!restore", "{ROOT}/main"), s("restore", "{ROOT}/main"), s("$", "ls -a; git -C main worktree list | cut -d' ' -f1 | sed \"s|$ROOT/||\"; git -C main for-each-ref --format='%(refname)'"))
	}
	conflicted("the path is taken", "w wt/newcomer mine")
	conflicted("the branch moved", "git -C main commit -q --allow-empty -m elsewhere; git -C main branch -f feature main")
	conflicted("the branch is gone", "git -C main branch -q -D feature")
	add("a restore whose branch is checked out", s("$", "fixture; w wt/a/text.txt e"), save, s("remove"), s("$", "git -C main worktree add -q ../other feature"), s("!restore", "{ROOT}/main"), s("$", "ls -a"))
	add("a restore whose configuration would not apply", s("$", "fixture; git -C wt sparse-checkout set a"), save, s("remove"), s("$", "git -C main config --unset extensions.worktreeConfig"), s("restore", "{ROOT}/main"))
	add("a restore that is taken back", s("$", "fixture; w wt/a/text.txt e"), save, s("remove"), s("restore", "{ROOT}/main"), s("takeBack", "{ROOT}/main", "{ROOT}/wt"), s("$", "ls -a"), s("takeBack", "{ROOT}/main", "{ROOT}/wt"), s("restore", "{ROOT}/main"), look)

	interrupted := func(name, stage string, steps ...[]string) {
		add("a removal that stopped: "+name, append([][]string{s("$", "fixture; w wt/a/text.txt e; w wt/notes.txt n"), look, save, s("$", "mv wt \".wt.attn-"+stage+"-$(git -C main rev-parse "+saveRef+" | cut -c1-12)\"")}, append(steps, s("$", "ls -a; ls main/.git/worktrees 2>/dev/null || true"))...)...)
	}
	interrupted("moved aside, removed again", "removing", s("remove"), s("remove"), s("restore", "{ROOT}/main"), look)
	interrupted("moved aside, restored", "removing", s("restore", "{ROOT}/main"))
	interrupted("moved aside, changed, removed again", "removing", s("$", "echo x > \"$(echo .wt.attn-*)/late\""), s("remove"), look)
	interrupted("moved aside, changed, and the path is taken", "removing", s("$", "echo x > \"$(echo .wt.attn-*)/late\"; w wt/mine x; mv wt taken; mkdir empty"), s("remove"))
	interrupted("checked, removed again", "removed", s("remove"), s("remove"), s("restore", "{ROOT}/main"), look)
	interrupted("checked, restored", "removed", s("restore", "{ROOT}/main"), look)
	add("a removal that left only the files of git", s("$", "fixture; w wt/a/text.txt e"), look, save, s("$", "rm -rf wt; ls main/.git/worktrees"), s("restore", "{ROOT}/main"), look)
	return all
}
