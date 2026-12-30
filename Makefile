.PHONY: git-hooks lint lint-go run build build-header build-linux-amd64 build-linux-arm64 build-pty-host build-pty-host-linux-amd64 build-pty-host-linux-arm64 publish-native-vt publish-ghostty-vt-wasm install install-staged install-daemon install-dev install-daemon-dev install-window-recorder dev test test-chief test-scripts test-v test-watch ingest-clickhouse ingest-clickhouse-stop clean generate-types ensure-go-jsonschema check-types check-blood check-home-gateway-compat generate-schema check-schema check-migrations build-app ensure-codesign-identity sign-app app-screenshot release

# Bare `make` does the full prod inner loop: install + open the app.
# `make install` is install-only (for scripts/CI that drive the launch
# separately). Same pattern mirrored for dev: `make dev` = install + open,
# `make install-dev` = install only.
.DEFAULT_GOAL := run

V ?= 0
ifeq ($(filter-out 0,$(V)),)
Q := @
MAKE_QUIET := --no-print-directory
else
Q :=
MAKE_QUIET :=
endif
export V
export ATTN_MAKE_UI := 1

export GOFLAGS := $(shell go env GOFLAGS) -trimpath
export CGO_CFLAGS := $(shell cat go-cgo-cflags)

BINARY_NAME=attn
DAEMON_BINARY_NAME=attnd
# Prod bundle. Referenced by the parse-time guard message and `sign-app`; every
# other instance's app path / bundle id comes at build+install time from
# `attn instance resolve` and its port from `attn instance claim-port`, never
# hardcoded here.
APP_BUNDLE=$(HOME)/Applications/attn.app
APP_BINARY=$(APP_BUNDLE)/Contents/MacOS/attn
# Which instance to build/install. Empty = the default/prod bundle. A named
# instance (e.g. `make install INSTANCE=agent7`) builds attn-agent7.app /
# com.attn.manager.agent7 with its own data dir + port. `make dev` ==
# `make install INSTANCE=dev`. See docs/internal/instances.md.
INSTANCE ?=
# An explicitly empty command-line INSTANCE indicates failed shell instance selection.
# Fail during parsing before any target can silently fall back to the prod bundle.
ifeq ($(origin INSTANCE),command line)
ifeq (,$(strip $(INSTANCE)))
$(error empty INSTANCE= passed on the command line — instance selection failed (e.g. an unset shell variable expanded to nothing), and proceeding would target the PROD bundle. Fix the instance selection (eval "$$(./attn instance-env <name>)") or pass INSTANCE=<name> explicitly)
endif
endif

# Every variable that outranks ATTN_INSTANCE when a path or endpoint resolves —
# mirrors config.RoutingOverrideEnv. ATTN_DATA_DIR and ATTN_PLUGIN_DIR were
# missing here on 2026-08-17, so `install INSTANCE=<name>` handed the instance's
# binary the production data dir and it adopted the production daemon.
INSTANCE_ROUTING_VARS = ATTN_DATA_DIR ATTN_SOCKET_PATH ATTN_DB_PATH ATTN_CONFIG_PATH ATTN_PLUGIN_DIR ATTN_WS_PORT
# What a command make sends to INSTANCE must not inherit from a shell routed to
# another instance or inside another instance's session, so ATTN_INSTANCE
# selects its target. A daemon it starts drops the session's variables itself.
INSTANCE_SELECT_UNSET = $(foreach var,$(INSTANCE_ROUTING_VARS),-u $(var)) -u ATTN_WRAPPER_PATH -u ATTN_INSIDE_APP -u ATTN_TERMINAL_ID -u ATTN_SESSION_ID -u ATTN_AGENT
# An install takes INSTANCE=<name> as the intent and drops the inherited routing,
# but the shell it ran from still points somewhere else — say so, because every
# other attn command in that shell will refuse (config.ValidateInstanceRouting).
WARN_LEAKED_ROUTING = leaked=""; for var in $(INSTANCE_ROUTING_VARS); do if printenv "$$var" >/dev/null; then leaked="$$leaked $$var"; fi; done; if [ -n "$$leaked" ]; then ui_row "routing" warn "ignoring inherited env:$$leaked" "this shell still routes elsewhere; select with attn instance-env"; fi
VERSION ?= $(shell bash ./scripts/version.sh)
CHANNEL ?= source
RELEASE_SOURCE ?= https://github.com/SolenesInc/attn/releases/download
REPOSITORY_PATH ?= $(CURDIR)
BUILD_TIME ?= $(shell date -u +"%Y-%m-%dT%H:%M:%SZ")
SOURCE_FINGERPRINT ?= $(shell bash ./scripts/source-fingerprint.sh --field fingerprint)
GIT_COMMIT ?= $(shell bash ./scripts/source-fingerprint.sh --field commit)
# Identity of the terminal-snapshot wire format. The PTY host computes it from
# the same script, so a bundle's worker and host agree by construction.
SNAPSHOT_FORMAT ?= $(shell bash ./scripts/snapshot-format.sh)
OUTPUT ?= $(BINARY_NAME)
DAEMON_OUTPUT ?= $(dir $(OUTPUT))$(DAEMON_BINARY_NAME)
CLI_TARGET ?=
ifneq (,$(CLI_TARGET))
ATTND_PROFILE := release
else ifneq (,$(filter-out default,$(shell echo '$(INSTANCE)' | tr A-Z a-z)))
ATTND_PROFILE := debug
else ifeq (build,$(filter-out build-pty-host,$(MAKECMDGOALS)))
ATTND_PROFILE := debug
else
ATTND_PROFILE := release
endif
ATTND_PROFILE := $(or $(ATTN_RUST_ATTND_PROFILE),$(ATTND_PROFILE))
ATTND_PROVIDE := $(if $(ATTN_RUST_ATTND_PROFILE)$(filter-out debug,$(ATTND_PROFILE)),provide,provide-in-worktree)
# Guards the macOS-only branches below (code signing, the lsof port check). It
# was used by three recipes and defined by none, so `$(UNAME_S)` expanded to
# empty and `install-daemon` skipped signing entirely: the copied binary kept its
# ad-hoc linker signature inside a properly signed bundle, and macOS answered
# `daemon ensure` with Killed: 9.
UNAME_S := $(shell uname -s)
# A Rust attnd is compiled without its identity, which this writes into a copy: STAMP_ATTND BUILT OUTPUT.
STAMP_ATTND = ATTN_VERSION='$(VERSION)' ATTN_CHANNEL='$(CHANNEL)' ATTN_BUILD_TIME='$(BUILD_TIME)' \
	ATTN_SOURCE_FINGERPRINT='$(SOURCE_FINGERPRINT)' ATTN_GIT_COMMIT='$(GIT_COMMIT)' \
	ATTN_PTY_HOST_SNAPSHOT_FORMAT='$(SNAPSHOT_FORMAT)' \
	ATTN_RELEASE_SOURCE='$(RELEASE_SOURCE)' ATTN_REPOSITORY_PATH='$(REPOSITORY_PATH)' \
	env -u GOOS -u GOARCH -u CC -u CXX -u CGO_ENABLED go run ./scripts/stamp-build attnd
# Honor the repository's .tool-versions even when an older standalone Zig is
# earlier on PATH.
ZIG ?= $(shell bash -c 'source scripts/lib/libghostty-vt.sh && vt_zig')
# Prefer a stable local development identity so macOS privacy grants survive
# source rebuilds. Contributors without a certificate retain the ad-hoc
# fallback; callers may override this with a pinned identity or fingerprint.
MACOS_CODESIGN_IDENTITY ?=

VT_GOOS := $(or $(GOOS),$(shell go env GOOS))
VT_GOARCH := $(or $(GOARCH),$(shell go env GOARCH))
VT_PLATFORM := $(VT_GOOS)_$(VT_GOARCH)
NATIVE_VT_LIB := third_party/ghostty-vt/$(VT_PLATFORM)/lib/libghostty-vt.a
NATIVE_VT_LIBS := $(addprefix third_party/ghostty-vt/,$(addsuffix /lib/libghostty-vt.a,darwin_arm64 linux_amd64 linux_arm64))
# Only the tuples that link the real cgo library need the archive; kept in
# lockstep with the //go:build constraint in internal/ghosttyvt.
ifeq ($(filter $(VT_PLATFORM),darwin_arm64 linux_amd64 linux_arm64),)
NATIVE_VT_DEP :=
else
NATIVE_VT_DEP := $(NATIVE_VT_LIB)
endif

ATTND_LINKED_FILES := $(addprefix internal/linked/native_paths_generated_,$(addsuffix .go,darwin_arm64 linux_amd64 linux_arm64))
ifeq ($(filter $(VT_PLATFORM),darwin_arm64 linux_amd64 linux_arm64),)
ATTND_LINKED_DEP :=
else
ATTND_LINKED_DEP := internal/linked/native_paths_generated_$(VT_PLATFORM).go
endif

.PHONY: $(ATTND_LINKED_FILES)
$(ATTND_LINKED_FILES):
	@target='$@'; platform=$${target#internal/linked/native_paths_generated_}; \
		./scripts/build-attnd-linked.sh "$${platform%.go}"

.PHONY: $(NATIVE_VT_LIBS)
$(NATIVE_VT_LIBS): ghostty-vt.pin scripts/build-libghostty-vt.sh scripts/lib/libghostty-vt.sh $(wildcard ghostty-vt-native.lock)
	@target='$@'; platform=$${target#third_party/ghostty-vt/}; platform=$${platform%%/*}; \
		goos=$${platform%%_*}; goarch=$${platform##*_}; \
		GHOSTTY_VT_GOOS=$$goos GHOSTTY_VT_GOARCH=$$goarch ./scripts/build-libghostty-vt.sh

# Rebuild the native archives for EVERY supported target from source and publish
# them as prebuilt assets. Run after changing the shared ghostty-vt.pin; needs
# zig 0.17.x (cross-compiles all targets from one
# host) and an authenticated gh. Commit the regenerated ghostty-vt-native.lock.
publish-native-vt:
	./scripts/publish-libghostty-vt.sh

# Mirror ghostty-org's prebuilt browser ghostty-vt.wasm for the pinned commit
# onto our own keyed release. Upstream's rolling "tip" is rebuilt on every
# commit, so the pin must BE that tip when this runs. Commit the regenerated
# ghostty-vt-wasm.lock.
publish-ghostty-vt-wasm:
	./scripts/publish-ghostty-vt-wasm.sh

git-hooks:
	@hooks="$$(git rev-parse --git-common-dir 2>/dev/null)/hooks" || exit 0; \
	git config --get core.hooksPath >/dev/null && exit 0; \
	ls "$$hooks" 2>/dev/null | grep -qv '\.sample$$' && exit 0; \
	git config core.hooksPath .githooks || [ "$$(git config --get core.hooksPath)" = .githooks ]

build-header:
	@if [ "$${ATTN_BUILD_HEADER_SHOWN:-0}" != 1 ]; then \
		bash -euo pipefail -c ' \
			source ./scripts/lib/build-ui.sh; \
			label="$$1"; instance="$$2"; attn="$$3"; version="$$4"; \
			port=""; \
			if [[ -n "$$instance" ]]; then \
				if [[ "$$instance" == dev ]]; then port=29849; \
				elif [[ -x "$$attn" ]]; then port="$$("$$attn" instance resolve --instance "$$instance" --field wsPort 2>/dev/null || true)"; fi; \
			fi; \
			ui_section "Building attn $$version" "($$label$${port:+, port $$port})"' \
			_ "$(or $(INSTANCE),default)" "$(INSTANCE)" "$(CURDIR)/$(OUTPUT)" "$(VERSION)"; \
	fi

build: build-header git-hooks generate-prompts $(NATIVE_VT_DEP)
	$(Q)built="$$(ATTN_RUST_ATTND_PROFILE='$(ATTND_PROFILE)' bash scripts/lib/rust-build-store.sh $(ATTND_PROVIDE) rust-attnd$(if $(CLI_TARGET), --target $(CLI_TARGET)))" && \
	bash ./scripts/check-attnd-carries-sync.sh "$$built" && \
	$(STAMP_ATTND) "$$built" "$(DAEMON_OUTPUT)"
	$(Q)bash ./scripts/rust-cli.sh build --out "$(OUTPUT)"$(if $(CLI_TARGET), --target $(CLI_TARGET))

# Outside Cargo's target folder, which mbx may empty once the build is over.
PTY_HOST_BINARY := dist/pty-host/attn-pty-host

build-pty-host: build-header $(NATIVE_VT_DEP)
	$(Q)mkdir -p $(dir $(PTY_HOST_BINARY))
	$(Q)built="$$(bash scripts/lib/rust-build-store.sh provide attn-pty-host)" && \
		cp "$$built" $(PTY_HOST_BINARY).new && mv -f $(PTY_HOST_BINARY).new $(PTY_HOST_BINARY)

# Cross-compile the headless Linux daemon from macOS. GOOS and GOARCH, on the sub-make's
# command line, choose its native VT archive; scripts/lib/rust-build-store.sh links with zig.
build-linux-amd64: build-header build-pty-host-linux-amd64
	$(Q)ATTN_BUILD_HEADER_SHOWN=1 $(MAKE) $(MAKE_QUIET) build GOOS=linux GOARCH=amd64 CLI_TARGET=x86_64-unknown-linux-gnu

build-linux-arm64: build-header build-pty-host-linux-arm64
	$(Q)ATTN_BUILD_HEADER_SHOWN=1 $(MAKE) $(MAKE_QUIET) build GOOS=linux GOARCH=arm64 CLI_TARGET=aarch64-unknown-linux-gnu

build-pty-host-linux-amd64: build-header third_party/ghostty-vt/linux_amd64/lib/libghostty-vt.a
	$(Q)mkdir -p dist/pty-host/linux_amd64
	$(Q)built="$$(bash scripts/lib/rust-build-store.sh provide attn-pty-host --target x86_64-unknown-linux-gnu)" && \
		cp "$$built" dist/pty-host/linux_amd64/attn-pty-host

build-pty-host-linux-arm64: build-header third_party/ghostty-vt/linux_arm64/lib/libghostty-vt.a
	$(Q)mkdir -p dist/pty-host/linux_arm64
	$(Q)built="$$(bash scripts/lib/rust-build-store.sh provide attn-pty-host --target aarch64-unknown-linux-gnu)" && \
		cp "$$built" dist/pty-host/linux_arm64/attn-pty-host

GOTESTSUM=$(HOME)/go/bin/gotestsum

$(GOTESTSUM):
	go install gotest.tools/gotestsum@latest

DIFF_BASE ?= origin/main
GO_SUITE_IGNORES := ^(docs/|[^/]*\.md$$)
GO_SUITE_READS := ^docs/guide/(.*\.go$$|tutorials/|reference/|diagrams/.*\.txt$$)
.PHONY: refuse-full-list
refuse-full-list:
	@scripts/refuse-full-list "make $(MAKECMDGOALS)" \
		"./scripts/test-go.sh --packages -run '^TestName$$' ./internal/daemon" \
		"(cd rust && cargo test --locked -p <crate> <test name>)" \
		"(cd native && cargo test --locked -p <crate> <test name>)" \
		"make test-scripts SCRIPT_TESTS=scripts/<name>_test.sh"

test: refuse-full-list git-hooks $(NATIVE_VT_DEP)
	@changed="$$(git diff --name-only "$$(git merge-base HEAD $(DIFF_BASE))" && git ls-files --others --exclude-standard)" || changed=unknown; \
	if [ -z "$(FORCE)" ] && ! printf '%s' "$$changed" | grep -qE '$(GO_SUITE_READS)' && ! printf '%s' "$$changed" | grep -qvE '$(GO_SUITE_IGNORES)'; then \
		echo "make test: skipped the Go suite, only docs changed since $(DIFF_BASE). FORCE=1 runs it."; \
	else ./scripts/test-go.sh; fi

ingest-clickhouse:
	@./scripts/ingest-clickhouse.sh start

ingest-clickhouse-stop:
	@./scripts/ingest-clickhouse.sh stop

SCRIPT_TESTS ?= $(sort $(wildcard scripts/*_test.sh))
test-scripts: $(if $(filter file,$(origin SCRIPT_TESTS)),refuse-full-list)
	@rustup --quiet toolchain install --no-self-update
	@bash -euo pipefail -c ' \
		[ "$$#" -eq 0 ] && exit 0; \
		work="$$(mktemp -d "$${TMPDIR:-/tmp}/attn-script-tests.XXXXXX")"; trap "rm -rf \"$$work\"" EXIT; \
		pids=(); names=(); logs=(); i=0; \
		for script_test in "$$@"; do \
			log="$$work/$$i.log"; \
			bash "$$script_test" >"$$log" 2>&1 & \
			pids+=("$$!"); names+=("$$script_test"); logs+=("$$log"); i=$$((i + 1)); \
		done; \
		failed=0; \
		for idx in "$${!pids[@]}"; do \
			if wait "$${pids[$$idx]}"; then cat "$${logs[$$idx]}"; \
			else cat "$${logs[$$idx]}" >&2; echo "script test failed: $${names[$$idx]}" >&2; failed=1; fi; \
		done; \
		exit "$$failed"' _ $(SCRIPT_TESTS)

# Verbose test output (shows all test names as they run)
test-v: refuse-full-list $(NATIVE_VT_DEP)
	./scripts/test-go.sh -v

# Watch mode - re-runs tests on file changes
test-watch: refuse-full-list $(GOTESTSUM) $(NATIVE_VT_DEP) $(ATTND_LINKED_DEP)
	$(GOTESTSUM) --watch --format testdox -- ./...

# Stamped because pnpm leaves the directory's mtime behind the lockfile's,
# which would otherwise reinstall on every run.
PHONE_CORE_NODE_MODULES := mobile/core/node_modules/.attn-installed
$(PHONE_CORE_NODE_MODULES): mobile/core/package.json mobile/core/pnpm-lock.yaml
	pnpm --dir mobile/core install --frozen-lockfile
	@touch $@

PHONE_APP_NODE_MODULES := mobile/app/node_modules/.attn-installed
$(PHONE_APP_NODE_MODULES): mobile/app/package.json mobile/app/pnpm-lock.yaml
	pnpm --dir mobile/app install --frozen-lockfile
	@touch $@

HARNESS_NODE_MODULES := app/node_modules/.attn-installed
$(HARNESS_NODE_MODULES): app/package.json app/pnpm-lock.yaml
	pnpm --dir app install --frozen-lockfile
	@touch $@

BROWSER_RUNTIME_NODE_MODULES := native/browser-runtime/node_modules/.attn-installed
$(BROWSER_RUNTIME_NODE_MODULES): native/browser-runtime/package.json native/browser-runtime/pnpm-lock.yaml
	pnpm --dir native/browser-runtime install --frozen-lockfile
	@touch $@

PROMPT_EDITOR_NODE_MODULES := cmd/prompt-editor/node_modules/.attn-installed
$(PROMPT_EDITOR_NODE_MODULES): cmd/prompt-editor/package.json cmd/prompt-editor/pnpm-lock.yaml
	pnpm --dir cmd/prompt-editor install --frozen-lockfile
	@touch $@

PROMPT_EDITOR_BUNDLE := cmd/prompt-editor/web/sheet/dist/sheet.js
$(PROMPT_EDITOR_BUNDLE): $(PROMPT_EDITOR_NODE_MODULES) cmd/prompt-editor/build.mjs $(wildcard cmd/prompt-editor/web/sheet/*.js)
	node cmd/prompt-editor/build.mjs

LINT_NODE_MODULES := lint/node_modules/.attn-installed
$(LINT_NODE_MODULES): lint/package.json lint/pnpm-lock.yaml
	pnpm --dir lint install --frozen-lockfile
	@touch $@

SCHEMA_NODE_MODULES := internal/protocol/schema/node_modules/.attn-installed
$(SCHEMA_NODE_MODULES): internal/protocol/schema/package.json internal/protocol/schema/pnpm-lock.yaml
	pnpm --dir internal/protocol/schema install --frozen-lockfile
	@touch $@

# The Chief: every Go test whose name mentions the chief
test-chief: $(NATIVE_VT_DEP)
	./scripts/test-go.sh --packages -run '[Cc]hief' -count=1 ./internal/... ./cmd/attnd/...

lint: lint-go lint-js

GO_PACKAGES ?= ./...

.PHONY: compile-go check-go check-js-tools lint-harness lint-js check-mobile check-harness check-browser-runtime check-cli check-native check-rust harness-table test-rust-claude-sdk test-native test-native-wire
compile-go: $(NATIVE_VT_DEP)
	go list -test -deps -export $(GO_PACKAGES) >/dev/null

# cgocall alone reads the cgo files that a package was compiled from. Under -trimpath the shared build cache names them
# in the worktree that compiled them first, and vet fails once that worktree is gone.
check-go: lint-go
	go vet -cgocall=false ./...
	go vet -tags realclaude ./cmd/attnd
	GOFLAGS='$(GOFLAGS) -trimpath=false' go vet -cgocall $$(go list -f '{{if .CgoFiles}}{{.ImportPath}}{{end}}' ./...)

lint-go: $(NATIVE_VT_DEP)
	go tool staticcheck $(GO_PACKAGES)
	go run ./scripts/testlint
	@deps=$$(go list -deps ./cmd/...) || exit 1; \
	if printf '%s\n' "$$deps" | grep -E '/internal/(testworld|fakeagent)$$'; then \
		echo "the shipped binaries must not import the test worlds listed above" >&2; exit 1; \
	fi
	@importers=$$(go list -f '{{.ImportPath}} {{join .Imports " "}} {{join .TestImports " "}} {{join .XTestImports " "}}' ./...) || exit 1; \
	if printf '%s\n' "$$importers" | grep -v '^github.com/victorarias/attn/internal/script ' | grep 'github.com/buke/quickjs-go'; then \
		echo "only internal/script may import the QuickJS binding, so attn can replace the binding in one package" >&2; exit 1; \
	fi
	@deps=$$(go list -deps ./internal/sessionmonitor) || exit 1; \
	if printf '%s\n' "$$deps" | grep -E '/internal/(daemon|store|garden)(/|$$)'; then \
		echo "internal/sessionmonitor must not import the home's packages listed above: it reads only its Policy, View and Host" >&2; exit 1; \
	fi

lint-harness:
	go run ./scripts/harnesslint

lint-js: $(LINT_NODE_MODULES)
	pnpm --dir lint test
	lint/node_modules/.bin/oxlint --deny-warnings sdk cmd/prompt-editor/web cmd/prompt-editor/test app/scripts internal/daemon/testdata/artifact-browser

check-js-tools: lint-js check-harness check-browser-runtime

check-mobile: $(LINT_NODE_MODULES) $(PHONE_CORE_NODE_MODULES) $(PHONE_APP_NODE_MODULES)
	cd mobile/core && pnpm run check
	cd mobile/app && pnpm run check

check-harness: $(HARNESS_NODE_MODULES)
	pnpm --dir app test

check-browser-runtime: $(BROWSER_RUNTIME_NODE_MODULES)
	cd native/browser-runtime && pnpm run check
	@git diff --quiet -- native/crates/attn-app/src/browser/runtime.js || { \
		echo "native/crates/attn-app/src/browser/runtime.js differs from a fresh build of native/browser-runtime. Commit the file this check just rebuilt." >&2; \
		exit 1; \
	}

PYTHON_WITH_TOMLLIB = $(shell for python in python3 python3.14 python3.13 python3.12 python3.11; do "$$python" -c 'import tomllib' 2>/dev/null && exec echo "$$python"; done; echo python3)

check-cli:
	$(PYTHON_WITH_TOMLLIB) -c 'import json, pathlib, subprocess, sys, tomllib; pkgs = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd="cli"))["packages"]; bad = [p["manifest_path"] for p in pkgs if (l := tomllib.loads(pathlib.Path(p["manifest_path"]).read_text("utf-8")).get("lints")) != {"workspace": True} or l["workspace"] is not True]; sys.exit("cli manifests do not inherit [lints] workspace = true:\n" + "\n".join(f"  {p}" for p in sorted(bad))) if bad else None'
	cd cli && cargo fmt --all -- --check
	cd cli && cargo clippy --locked --all-targets -- -D warnings

check-native: $(NATIVE_VT_DEP)
	scripts/native-clippy-allows
	scripts/native-color-policy
	scripts/native-host-reads
	scripts/native-test-key-labels
	$(PYTHON_WITH_TOMLLIB) scripts/cargo-feature-drift native
	cd native && cargo fmt --all --check
	cd native && cargo clippy --locked --workspace --all-targets -- -D warnings

check-rust:
	$(PYTHON_WITH_TOMLLIB) scripts/cargo-feature-drift rust
	scripts/check-attnd-unit-tests
	scripts/check-attnd-crates
	scripts/rust-saved-paths
	cd rust && cargo fmt --all --check
	cd rust && cargo clippy --locked --workspace --all-targets -- -D warnings

CLAUDESDK_EXAMPLES := $(CURDIR)/rust/target/debug/examples

harness-table:
	cd rust && ATTN_HARNESS_TABLE_WRITE=1 cargo test --locked -p attn-chats --test plays the_guide_shows_what_each_harness_can_do

test-rust-claude-sdk:
	cd rust && cargo test --locked -p attn-claude-sdk --test contract --test sweep
	cd rust && cargo build --locked -p attn-claude-sdk --example port_driver --example transcript_call
	ATTN_CLAUDESDK_DRIVER=$(CLAUDESDK_EXAMPLES)/port_driver ATTN_CLAUDESDK_TRANSCRIPTS=$(CLAUDESDK_EXAMPLES)/transcript_call \
		go tool test-history capture go -- -count=1 -run 'ReplayThroughTheRustDriver|EveryTranscriptCaseReplays' ./internal/sdkparity/portdriver

check-pty-host:
	cargo fmt --manifest-path pty-host/Cargo.toml -- --check
	cargo clippy --manifest-path pty-host/Cargo.toml --all-targets -- -D warnings
	cargo test --manifest-path pty-host/Cargo.toml

SHARED_HOST_WIRE_TESTS := ^(TestAClientAttachingMidFloodContinuesFromItsSnapshotWithoutAGapOrARepeat|TestAPtyResizeIsEchoedOnceInStreamOrderKeepingTheCellSizeWhenPixelsAreUnusable|TestAProgramReadsThePixelGeometryOfItsLastResize|TestAPasteAProgramIsNotReadingLeavesOtherPanesResponsiveAndArrivesWhole|TestInputBeyondTheQueueLimitIsRefusedNamingTheLimit|TestEmptyInputLeavesTheTerminalTakingInput|TestAnnotationsTheAgentsTerminalWillNotTakeKeepTheDraft|TestADeliveryAProgramIsNotReadingFailsAndNeverArrivesLater|TestAQuickCaptureTheAgentsTerminalWillNotTakeStaysUnread|TestInputDuringADeliveryIsAnsweredWhileTheDeliveryWaitsForItsTerminal|TestATypedShellThatReadsPastesHoldsItsLinesAtTheFirstPromptAsOnePasteThatNeverRuns|TestATypedShellThatIgnoresPastesGetsItsLinesAtTheFirstPromptQuotedSoTheyNeverRun)$$
SHARED_HOST_MAC_TESTS := ^(TestAProgramInAShellTile|TestRestartNowLetsARunningTurnFinish|TestASharedCodexTerminalOpenedAfterADaemonRestart)

test-pty-upgrade: export ATTN_TEST_PTY_HOST = $(abspath $(PTY_HOST_BINARY))
test-pty-upgrade: build-pty-host
	env -u ATTN_TEST_PTY_HOST bash scripts/test-pty-upgrade.sh
	./scripts/test-go.sh --packages -race ./internal/ptybackend -run '^TestSharedHost_' -count=1
	./scripts/test-go.sh --packages ./internal/daemon -run '$(SHARED_HOST_WIRE_TESTS)' -count=1
	$(if $(filter Darwin,$(UNAME_S)),./scripts/test-go.sh --packages -race ./cmd/attnd -run '$(SHARED_HOST_MAC_TESTS)' -count=1)

MAC_CHECKS := mac-check-app mac-check-modules mac-check-cli mac-check-native mac-check-rust mac-check-daemon mac-check-testworld mac-check-attnsync mac-check-pty-upgrade
.PHONY: check-pty-host test-pty-upgrade mac-checks mac-check-app-build $(MAC_CHECKS)

# 2026-12-30: at the 256 open files that macOS gives a terminal, 46 of the Rust tests failed on 16 threads.
mac-checks: refuse-full-list
	@ulimit -n 10240 && caffeinate -di env $(INSTANCE_SELECT_UNSET) -u ATTN_INSTANCE KILN=local $(MAKE) --keep-going CI=true $(MAC_CHECKS)

mac-check-cli: check-cli
	cd cli && cargo test --locked

mac-check-native: check-native
	cd native && cargo test --locked --no-fail-fast --workspace
	cd rust/attnd-linked && cargo test --locked --no-fail-fast --workspace

mac-check-rust: check-rust
	cd rust && RUST_TEST_THREADS=16 cargo test --locked --no-fail-fast --workspace --exclude attn-testworld
	$(MAKE) test-rust-claude-sdk

mac-check-daemon:
	ATTN_GO_TEST_MAX_JOBS=2 ATTN_GO_TEST_SERIAL_ATTN=1 ./scripts/test-go.sh \
		--job daemon-1 --job daemon-2 --job daemon-3 --job daemon-4 \
		--job attn-1 --job attn-2 --job attn-3 --job attn-4 --job attn-5 --job attn-6 -v
	./scripts/test-go.sh --packages -count=1 -v ./internal/bridge ./internal/ptybackend

mac-check-testworld:
	scripts/testworld.sh

mac-check-attnsync:
	scripts/test-attnsync.sh -v

mac-check-pty-upgrade: export ATTN_RUST_ATTND_PROFILE = debug
mac-check-pty-upgrade: check-pty-host
	$(MAKE) test-pty-upgrade

MAC_CHECK_INSTANCE := release-checks
MAC_CHECK_SCENARIOS = $(filter-out native-quick-capture,$(shell sed -n 's/^ *SCENARIOS: //p' .github/workflows/ci-macos.yml))

mac-check-app-build:
	$(MAKE) build-app INSTANCE=$(MAC_CHECK_INSTANCE) ATTN_RUST_ATTND_PROFILE=debug MACOS_CODESIGN_IDENTITY=-

mac-check-app: mac-check-app-build
	pnpm --dir app install --frozen-lockfile
	$(MAKE) install-staged INSTANCE=$(MAC_CHECK_INSTANCE)
	trap './attn instance clean $(MAC_CHECK_INSTANCE)' EXIT; \
		ATTN_INSTANCE=$(MAC_CHECK_INSTANCE) ATTN_HARNESS_INSTANCE=$(MAC_CHECK_INSTANCE) \
		pnpm --dir app run real-app:serial-matrix -- $(addprefix --scenario ,$(MAC_CHECK_SCENARIOS))

mac-check-modules: mac-check-app-build
	trap './attn instance clean $(MAC_CHECK_INSTANCE)' EXIT; \
		bin="$$PWD/native/target/staged/$$(./attn instance resolve --instance $(MAC_CHECK_INSTANCE) --field appName).app/Contents/MacOS" && \
			ATTN_MODULE_CHECK_BIN="$$bin/attn-module-check" ATTN_E2E_BIN="$$bin/attn" \
			./scripts/test-go.sh --packages -run '^TestModules' -v ./internal/daemon

test-native: refuse-full-list $(NATIVE_VT_DEP)
	cd native && cargo test --workspace --locked

test-native-wire: refuse-full-list $(NATIVE_VT_DEP)
	cd native && cargo test --locked -p attn-app --test wire

# Installing the PROD bundle while ATTN_INSTANCE is set is almost always
# a mistake — it blows away the live install a developer is using. The
# guard fires during Make's parse phase so we fail *before* the expensive
# app build, not after.
#
# Includes the default goal (`run`, invoked as bare `make`) — without it,
# `ATTN_INSTANCE=dev make` would silently reinstall the prod bundle.
# The empty-goal case (bare `make`) is represented by the current
# DEFAULT_GOAL ("run"); we substitute that in so the check catches it.
GUARDED_PROD_TARGETS := run install install-staged install-daemon
ACTIVE_GOALS := $(if $(MAKECMDGOALS),$(MAKECMDGOALS),$(.DEFAULT_GOAL))
GUARDED_INVOCATION := $(filter $(GUARDED_PROD_TARGETS),$(ACTIVE_GOALS))
ifneq (,$(GUARDED_INVOCATION))
ifneq (,$(ATTN_INSTANCE))
ifeq (,$(INSTANCE))
# Bare (prod) install while an instance is active in the shell — almost always a
# mistake that would clobber the live prod bundle.
$(error ATTN_INSTANCE=$(ATTN_INSTANCE) is set but `make $(firstword $(ACTIVE_GOALS))` targets the PROD bundle ($(APP_BUNDLE)). Build that instance with `make $(firstword $(ACTIVE_GOALS)) INSTANCE=$(ATTN_INSTANCE)`, or target prod explicitly with `env -u ATTN_INSTANCE make $(firstword $(ACTIVE_GOALS))`)
else ifneq ($(ATTN_INSTANCE),$(INSTANCE))
# Build/runtime consistency (instances design, safety #2): you cannot build
# agent7's app while your shell says you are agent8.
$(error build/runtime mismatch: ATTN_INSTANCE=$(ATTN_INSTANCE) but INSTANCE=$(INSTANCE). Refusing to build a different instance than your shell. Re-run with INSTANCE=$(ATTN_INSTANCE), or unset ATTN_INSTANCE)
endif
endif
endif

# LaunchServices only forwards shell overrides named with `open --env`. A named
# instance's app opens in the background and keeps itself from activating, so
# agents' instances never take focus; the production app comes to the front.
MACOS_OPEN := open$(if $(INSTANCE), -g --env MAC_APP_QUIET=1,)$(if $(filter undefined,$(origin ATTN_AUTOMATION)),, --env "ATTN_AUTOMATION=$(ATTN_AUTOMATION)")

# Build + install + open the INSTANCE's app (bare `make` = prod). Every path is
# derived from the single authority so a named instance opens its own bundle.
run: install
	$(Q)set -e; \
	attn="$(CURDIR)/$(OUTPUT)"; \
	app_path="$$("$$attn" instance resolve --instance "$(INSTANCE)" --field appPath)"; \
	if [ "$(UNAME_S)" = "Darwin" ]; then \
		$(MACOS_OPEN) "$$app_path"; \
	else \
		app_exec="$$("$$attn" instance resolve --instance "$(INSTANCE)" --field appExecutable)"; \
		data_dir="$$("$$attn" instance resolve --instance "$(INSTANCE)" --field dataDir)"; \
		mkdir -p "$$data_dir"; \
		setsid "$$app_exec" </dev/null >>"$$data_dir/app.log" 2>&1 & \
	fi; \
	bash -c 'source ./scripts/lib/build-ui.sh; \
		if ui_color_enabled 1; then \
			printf "%sLaunched%s %s%s%s\n" "$$_ui_ok_bold" "$$_ui_reset" "$$_ui_dim" "$$1" "$$_ui_reset"; \
		else \
			printf "Launched %s\n" "$$1"; \
		fi' _ "$$app_path"

INSTALL_APP_TREE = INSTANCE="$(INSTANCE)" BUILT_ATTN="$(CURDIR)/$(OUTPUT)" WORKTREE="$(CURDIR)" \
	INSTANCE_SELECT_UNSET="$(INSTANCE_SELECT_UNSET)" INSTANCE_ROUTING_VARS="$(INSTANCE_ROUTING_VARS)" \
	bash ./scripts/install-app-tree.sh

# The Linux platforms this machine builds for its fleet, from the INSTANCE's
# daemon: the home's own platform when this machine is not the home, and each
# ssh outpost's. Empty when no daemon answers or its build predates
# fleet_platforms.
FLEET_PLATFORMS = $(if $(INSTANCE),env $(INSTANCE_SELECT_UNSET) ATTN_INSTANCE="$(INSTANCE)") "$(abspath $(DAEMON_OUTPUT))" update status --json 2>/dev/null \
	| jq -r '(.fleet_platforms // []) as $$fleet | (if .outpost then $$fleet else $$fleet[1:] end) | unique | map(select(startswith("linux/"))) | .[]'

# The INSTANCE's daemon installs the staged tree the way the app's Update does:
# it stages each outpost but those named in WITHOUT, restarts on the new build
# and switches them. On a machine that dials its home it stages the home and
# the home's outposts first and switches the home. Exit 3 means it runs no
# such update, such as with no daemon (attn update start --help lists them),
# and make installs the tree itself.
UPDATE_START = $(if $(INSTANCE),env $(INSTANCE_SELECT_UNSET) ATTN_INSTANCE="$(INSTANCE)") "$(abspath $(DAEMON_OUTPUT))" update start \
	--staged "$(CURDIR)" $(foreach outpost,$(WITHOUT),--without "$(outpost)")

# Install-only (no open). `make install` = prod; `make install INSTANCE=agent7`
# = the isolated agent7 bundle. Resources resolved from `attn instance resolve`.
# The outposts' binaries build while the app builds, and a failed one only
# leaves Update to build it. `make install WITHOUT=<outpost>` leaves an outpost
# out of the update.
install: build-header ensure-codesign-identity build build-pty-host
	$(Q)set -e; builds=""; \
	for platform in $$($(FLEET_PLATFORMS)); do \
		log="dist/outpost/$${platform#linux/}.log"; mkdir -p dist/outpost; \
		if [ -n "$(V)" ] && [ "$(V)" != 0 ]; then \
			bash -c 'source ./scripts/lib/build-ui.sh; ui_row "$$1" dim "building for outposts" "log: $$2"' _ "$$platform" "$$log"; \
		fi; \
		ATTN_BUILD_HEADER_SHOWN=1 ATTN_COLOR=never INSTANCE="$(INSTANCE)" INSTANCE_SELECT_UNSET="$(INSTANCE_SELECT_UNSET)" \
			bash ./scripts/build-outpost-binaries.sh "$$platform" >"$$log" 2>&1 & \
		builds="$$builds $$!:$$platform:$$log"; \
	done; \
	app=0; $(BUILD_APP_INSTANCE) || app=$$?; \
	for build in $$builds; do \
		pid="$${build%%:*}"; rest="$${build#*:}"; platform="$${rest%%:*}"; log="$${rest#*:}"; \
		waited=0; \
		if kill -0 "$$pid" 2>/dev/null; then \
			if bash -c 'source ./scripts/lib/build-ui.sh; ui_color_enabled 1 && [ -t 1 ] && ui_live "$$1" "waiting for outpost build…"' _ "$$platform"; then waited=1; fi; \
		fi; \
		if wait "$$pid"; then \
			_ui_live_open=$$waited bash -c 'source ./scripts/lib/build-ui.sh; \
				last="$$(tail -n 1 "$$2")"; \
				detail="$${last#*cached for outposts }"; \
				if [[ "$$detail" == "$$last" ]]; then detail=""; fi; \
				detail="$${detail#· }"; \
				if _ui_is_verbose; then ui_row "$$1" ok "cached for outposts" "$${detail:+$${detail} · }log: $$2"; \
				else ui_row "$$1" ok "cached for outposts" "$$detail"; fi' _ "$$platform" "$$log"; \
		else \
			_ui_live_open=$$waited bash -c 'source ./scripts/lib/build-ui.sh; \
				ui_row "$$1" warn "failed (Update will build it)" "log: $$2"' _ "$$platform" "$$log"; \
			tail -n 20 "$$log" >&2; \
		fi; \
	done; \
	exit $$app
	$(Q)printf '\n'; \
	update_err="$$(mktemp "$${TMPDIR:-/tmp}/attn-update-err.XXXXXX")"; \
	trap 'rm -f "$$update_err"' EXIT; \
	status=0; $(UPDATE_START) 2>"$$update_err" || status=$$?; \
	if [ "$$status" -eq 3 ]; then \
		if [ -n "$(V)" ] && [ "$(V)" != 0 ] && [ -s "$$update_err" ]; then cat "$$update_err" >&2; fi; \
		rm -f "$$update_err"; trap - EXIT; \
		$(INSTALL_APP_TREE); \
	else \
		if [ -s "$$update_err" ]; then cat "$$update_err" >&2; fi; \
		rm -f "$$update_err"; trap - EXIT; \
		exit "$$status"; \
	fi

install-staged:
	$(Q)$(INSTALL_APP_TREE)

# Fast path: swap just the daemon sidecar into the already-installed INSTANCE
# bundle, re-sign, and restart its daemon. `make install-daemon INSTANCE=agent7`.
install-daemon: build-header ensure-codesign-identity build build-pty-host
	$(Q)bash -eo pipefail -c ' \
		source ./scripts/lib/build-ui.sh; \
		instance="$$1"; attn="$$2"; daemon_out="$$3"; cli_out="$$4"; pty_host="$$5"; identity_override="$$6"; worktree="$$7"; \
		label="$$("$$attn" instance resolve --instance "$$instance" --field label)"; \
		ws_port="$$("$$attn" instance resolve --instance "$$instance" --field wsPort)"; \
		app_bundle="$$("$$attn" instance resolve --instance "$$instance" --field appPath)"; \
		app_binary="$$("$$attn" instance resolve --instance "$$instance" --field appDaemon)"; \
		if [[ ! -d "$$app_bundle" ]]; then \
			echo "No installed app at $$app_bundle; run make install$${instance:+ INSTANCE=$$instance} first" >&2; \
			exit 1; \
		fi; \
		printf "\n"; \
		ui_section "Installing attn daemon" "($$label$${instance:+, port $$ws_port})"; \
		: "Rename, not overwrite: Linux refuses to write a running executable"; \
		: "(ETXTBSY), while a rename leaves the running inode alone."; \
		bash ./scripts/check-attnd-carries-sync.sh "$$daemon_out"; \
		cp "$$daemon_out" "$$app_binary.new"; \
		mv -f "$$app_binary.new" "$$app_binary"; \
		cli_binary="$$(dirname "$$app_binary")/attn"; \
		cp "$$cli_out" "$$cli_binary.new"; \
		mv -f "$$cli_binary.new" "$$cli_binary"; \
		host_binary="$$(dirname "$$app_binary")/attn-pty-host"; \
		cp "$$pty_host" "$$host_binary.new"; \
		mv -f "$$host_binary.new" "$$host_binary"; \
		if [[ "$(UNAME_S)" == "Darwin" ]]; then \
			identity="$$identity_override"; \
			if [[ -z "$$identity" ]]; then identity="$$(bash ./scripts/macos-codesign-identity.sh find)"; fi; \
			if [[ -z "$$identity" ]]; then identity="-"; fi; \
			ui_codesign --force --sign "$$identity" "$$app_binary"; \
			ui_codesign --force --sign "$$identity" "$$cli_binary"; \
			ui_codesign --force --sign "$$identity" "$$host_binary"; \
			ui_codesign --force --sign "$$identity" "$$app_bundle"; \
		fi; \
		run_daemon_ensure() { \
			if _ui_is_verbose; then "$$@" >/dev/null; return $$?; fi; \
			local log rc=0; \
			log="$$(mktemp "$${TMPDIR:-/tmp}/attn-daemon-ensure.XXXXXX")"; \
			"$$@" >"$$log" 2>&1 || rc=$$?; \
			if [[ "$$rc" -ne 0 && -s "$$log" ]]; then cat "$$log" >&2; fi; \
			rm -f "$$log"; \
			return "$$rc"; \
		}; \
		if [[ -n "$$instance" ]]; then \
			$(WARN_LEAKED_ROUTING); \
			run_daemon_ensure env $(INSTANCE_SELECT_UNSET) ATTN_INSTANCE="$$instance" "$$app_binary" daemon ensure; \
			: "Same provenance record as the full install: a daemon-only install is"; \
			: "still this worktree claiming the instance."; \
			"$$attn" instance set-origin "$$instance" --worktree "$$worktree" >/dev/null || true; \
		else \
			run_daemon_ensure "$$app_binary" daemon ensure; \
		fi; \
		ui_row "daemon" dim "$$app_binary"' \
		_ "$(INSTANCE)" "$(CURDIR)/$(OUTPUT)" "$(DAEMON_OUTPUT)" "$(OUTPUT)" "$(CURDIR)/$(PTY_HOST_BINARY)" "$(MACOS_CODESIGN_IDENTITY)" "$(CURDIR)"

# `make dev` is THE command for the attn-on-attn inner loop: rebuild, reinstall,
# restart the dev daemon — without ever touching the prod install. It is now a
# thin alias for the instance-parameterized targets (INSTANCE=dev → attn-dev.app /
# com.attn.manager.dev / ~/.attn-dev / port 29849). `make install INSTANCE=<name>`
# is the general form; these aliases preserve the documented dev commands.
#
# These aliases target the dev instance UNCONDITIONALLY, so they clear the
# inherited ATTN_INSTANCE before recursing. Without that, an agent whose shell is
# scoped to its own instance (e.g. ATTN_INSTANCE=agent7 — the documented per-agent
# setup) would trip the build/runtime-mismatch guard (INSTANCE=dev != agent7) on
# the very command the docs hand them as the dev escape hatch. `make dev` means
# "I want the dev sibling, period", independent of the shell's instance.
#
# Run `eval "$(attn instance-env dev)"` (or `attn instance-env --fish dev | source`)
# in your shell if you want `attn ...` commands to target the dev daemon
# by default.
dev:
	$(Q)env -u ATTN_INSTANCE $(MAKE) $(MAKE_QUIET) run INSTANCE=dev

install-dev:
	$(Q)env -u ATTN_INSTANCE $(MAKE) $(MAKE_QUIET) install INSTANCE=dev

install-daemon-dev:
	$(Q)env -u ATTN_INSTANCE $(MAKE) $(MAKE_QUIET) install-daemon INSTANCE=dev

# Install the harness recorder outside the checkout so its stable bundle id,
# signature, and Screen Recording grant survive worktree replacement.
install-window-recorder: ensure-codesign-identity
	$(Q)identity="$(MACOS_CODESIGN_IDENTITY)"; \
	if [ -z "$$identity" ]; then identity="$$(bash ./scripts/macos-codesign-identity.sh find)"; fi; \
	cd app && MACOS_CODESIGN_IDENTITY="$$identity" node scripts/real-app-harness/install-window-recorder.mjs

clean:
	$(Q)rm -f $(BINARY_NAME) $(DAEMON_BINARY_NAME)

# Type generation pipeline: TypeSpec -> JSON Schema -> go-jsonschema/quicktype
#
# go-jsonschema is the third generator input, and it was the only one with no
# pin: the recipe ran whatever `go install` had last left behind. Two machines on
# different versions could disagree about generated.go the same way collation
# made them disagree about generated.ts, and check-types would blame the change
# rather than the tool. Bump this deliberately, and regenerate in the same commit.
GO_JSONSCHEMA_VERSION ?= v0.24.1
# Where `go install` actually puts it. The recipe hardcoded ~/go/bin, which is
# right only when GOBIN is unset — under asdf (and any other GOBIN) the install
# lands elsewhere and the recipe dies on a missing binary.
GO_BIN_DIR := $(or $(shell go env GOBIN),$(shell go env GOPATH)/bin)
GO_JSONSCHEMA := $(GO_BIN_DIR)/go-jsonschema

# Installs only on a version mismatch, so the usual run costs one `go version`
# and never touches the network.
ensure-go-jsonschema:
	@have=$$(go version -m $(GO_JSONSCHEMA) 2>/dev/null | awk '$$1=="mod"{print $$3}'); \
	if [ "$$have" != "$(GO_JSONSCHEMA_VERSION)" ]; then \
		echo "go-jsonschema: installing $(GO_JSONSCHEMA_VERSION) (have: $${have:-none})"; \
		go install github.com/atombender/go-jsonschema@$(GO_JSONSCHEMA_VERSION); \
	fi

# LC_ALL=C is load-bearing, not hygiene. The `*.json` globs below are sorted by
# the shell's collation, and quicktype names an anonymous type after whichever
# schema it meets first — so the same inputs under en_US.UTF-8 rename types in
# lockstep down the file (FileElement -> ChangedFileElement, and so on), a
# ~1200-line diff that says nothing. Generating under C makes the output depend
# only on the schemas.
generate-types: export LC_ALL = C
generate-types: ensure-go-jsonschema $(SCHEMA_NODE_MODULES) $(ATTND_LINKED_DEP)
	./scripts/blood run surfacegen.main -- internal/surface/kinds_generated.go native/crates/attn-tile/src/kinds/catalog_generated.rs internal/surface/kinds.d.luau internal/surface/reference.md mobile/core/src/surface/kinds.generated.ts rust/attn-modules/src/surface/catalog_generated.rs internal/surface/catalog/kinds_generated.go
	rm -rf internal/protocol/schema/tsp-output/json-schema
	cd internal/protocol/schema && pnpm exec tsp compile .
	$(GO_JSONSCHEMA) -p protocol --only-models --tags json --resolve-extension json \
		--capitalization ID --capitalization URL --capitalization SHA --capitalization PR --capitalization CI \
		-o internal/protocol/generated.go \
		internal/protocol/schema/tsp-output/json-schema/*.json
	node scripts/generate-protocol-version.mjs
	node scripts/generate-rust-protocol.mjs
	go run ./cmd/cligen cli/protocol/src/go_values.rs cli/testdata cli/attn/src internal/prompts/content internal mobile/core/src/goValues.generated.ts app/scripts/real-app-harness/goValues.generated.mjs rust/attn-foundation/src rust/attn-transcript/src rust/attn-modules/src/modules/guide
	rm -rf internal/protocol/schema/tsp-output-home-gateway
	cd internal/protocol/schema && pnpm exec tsp compile home_gateway.tsp --output-dir tsp-output-home-gateway
	$(GO_JSONSCHEMA) -p homegateway --only-models --tags json --resolve-extension json --capitalization ID --capitalization API \
		-o internal/protocol/homegateway/generated.go \
		internal/protocol/schema/tsp-output-home-gateway/json-schema/*.json
	# The @26.0.0 pin is the guarantee: npx otherwise resolves whatever's
	# latest on npm on every run, so an unpinned quicktype release can change
	# generated.ts out from under everyone with no signal beyond a
	# check-types diff (or, if flag defaults shift again, no diff at all).
	# --no-prefer-unions/--no-prefer-unknown are a style choice pinned
	# alongside it: real enums (usable as values, not just string literals) and
	# `any` index signatures. Those were quicktype's defaults until 26, which
	# flipped both preferences on — so the flags are only redundant with the
	# version pin for as long as both stay put. Keep them explicit.
	npx quicktype@26.0.0 \
		--src internal/protocol/schema/tsp-output-home-gateway/json-schema/*.json \
		--src-lang schema --lang typescript \
		--no-prefer-unions --no-prefer-unknown \
		-o mobile/core/src/homeGateway/generated.ts
	node scripts/generate-home-gateway.mjs
	node scripts/generate-rust-home-gateway.mjs
	npx quicktype@26.0.0 \
		--src internal/protocol/schema/tsp-output/json-schema/Chat*Row.json \
		--src internal/protocol/schema/tsp-output/json-schema/ChatState.json \
		--src internal/protocol/schema/tsp-output/json-schema/ChatStopTarget.json \
		--src-lang schema --lang typescript \
		--just-types --readonly --prefer-unions --prefer-unknown \
		-o mobile/core/src/chat/rows.generated.ts

# CI check: verify generated files are up-to-date.
#
# This flags *committed* drift, which is what CI sees. generate-types rewrites
# the files in place first, so an uncommitted hand-edit is overwritten before the
# diff runs and this passes silently — commit the edit if you are trying to
# reproduce a drift failure locally.
check-types: generate-types
	git diff --exit-code internal/surface/kinds_generated.go internal/surface/catalog/kinds_generated.go native/crates/attn-tile/src/kinds/catalog_generated.rs internal/surface/kinds.d.luau internal/surface/reference.md rust/attn-modules/src/surface/catalog_generated.rs mobile/core/src/surface/kinds.generated.ts internal/protocol/generated.go internal/protocol/placement_generated.go internal/protocol/protocol_version.go internal/protocol/homegateway rust/attn-links/src/homegateway/generated.rs mobile/core/src/homeGateway/generated.ts mobile/core/src/homeGateway/version.ts mobile/core/src/chat/rows.generated.ts mobile/core/src/goValues.generated.ts app/scripts/real-app-harness/goValues.generated.mjs cli/protocol/src/generated.rs cli/protocol/src/go_values.rs cli/protocol/src/placements.rs rust/attn-foundation/src/setting/generated.rs rust/attn-foundation/src/command/generated.rs rust/attn-transcript/src/prompts/hints/generated.rs rust/attn-modules/src/modules/guide/generated.rs cli/testdata 'cli/attn/src/commands/*/help_generated.rs' 'cli/attn/src/commands/*/table_generated.rs' cli/attn/src/commands/top_level_generated.rs internal/protocol/commands_generated.go internal/command/args_generated.go internal/daemon/agent_tools_generated.json internal/prompts/tool_families_generated.go internal/prompts/hints_generated.go internal/prompts/content/agents/references/garden.md || { \
		echo "generated files are out of date; run \`make generate-types\` and commit the changes" >&2; \
		exit 1; \
	}

check-blood:
	./scripts/blood check
	./scripts/blood lint
	./scripts/blood test

# Refuses a Home Gateway API change that is not an addition to the schema on origin/main.
HOME_GATEWAY_COMPAT_BASE ?= origin/main

check-home-gateway-compat:
	HOME_GATEWAY_COMPAT_BASE="$(HOME_GATEWAY_COMPAT_BASE)" scripts/check-home-gateway-compat

.PHONY: check-cloud-relay-privacy
check-cloud-relay-privacy:
	scripts/check-cloud-relay-privacy

MIGRATION_BASE ?= origin/main

check-migrations:
	go run ./cmd/db-migrations check-history --base "$(MIGRATION_BASE)"

generate-schema:
	go run ./scripts/generate-schema --image > internal/store/schema.sqlite.gz
	go run ./scripts/generate-schema > internal/store/schema.sql

check-schema:
	@dump=$$(mktemp); image=$$(mktemp); trap 'rm -f "$$dump" "$$image"' EXIT; \
		go run ./scripts/generate-schema > "$$dump" && \
		(diff -u internal/store/schema.sql "$$dump" || { echo "internal/store/schema.sql is out of date; run \`make generate-schema\` and commit internal/store/schema.sql and internal/store/schema.sqlite.gz" >&2; exit 1; }) && \
		go run ./scripts/generate-schema --image > "$$image" && \
		(cmp internal/store/schema.sqlite.gz "$$image" || { echo "internal/store/schema.sqlite.gz is out of date; run \`make generate-schema\` and commit internal/store/schema.sql and internal/store/schema.sqlite.gz" >&2; exit 1; })

# Build the packaged app for $(INSTANCE) (empty = prod).
# scripts/build-app-instance.sh takes the bundle metadata from
# `attn instance resolve`, claims the port with `attn instance claim-port`, and
# stamps the instance, its port and its bundle id into the finished
# app so it can never point at another instance's daemon.
PACKED_ATTND = $(abspath $(DAEMON_OUTPUT))
BUILD_APP_INSTANCE = ATTN_BUILD_HEADER_SHOWN=1 INSTANCE="$(INSTANCE)" ATTN_BIN="$(CURDIR)/$(OUTPUT)" \
	ATTND_BIN="$(PACKED_ATTND)" \
	ATTN_PTY_HOST_BIN="$(CURDIR)/$(PTY_HOST_BINARY)" \
	VERSION='$(VERSION)' CHANNEL='$(CHANNEL)' GIT_COMMIT='$(GIT_COMMIT)' BUILD_TIME='$(BUILD_TIME)' \
	MACOS_CODESIGN_IDENTITY='$(MACOS_CODESIGN_IDENTITY)' \
	bash ./scripts/build-app-instance.sh

build-app: build-header ensure-codesign-identity build build-pty-host
	$(Q)$(BUILD_APP_INSTANCE)

ensure-codesign-identity:
	$(Q)if [ "$(UNAME_S)" = "Darwin" ]; then \
		bash -euo pipefail -c ' \
			source ./scripts/lib/build-ui.sh; \
			identity="$$1"; \
			if [[ -z "$$identity" ]]; then identity="$$(bash ./scripts/macos-codesign-identity.sh ensure)"; fi; \
			if [[ "$$identity" == "-" ]]; then \
				ui_row "codesign" warn "ad-hoc signing" "no stable macOS signing identity"; \
			elif _ui_is_verbose; then \
				ui_row "codesign" dim "$$identity"; \
			fi' _ "$(MACOS_CODESIGN_IDENTITY)"; \
	fi

app-screenshot:
	cd app && node scripts/real-app-harness/capture-app-screenshot.mjs $(if $(SCREENSHOT_PATH),--path "$(SCREENSHOT_PATH)",) $(APP_SCREENSHOT_FLAGS)

# Sign the installed app and bundled CLI/daemon sidecar using the configured
# stable identity when available; falls back to ad-hoc without a certificate.
sign-app: ensure-codesign-identity
	$(Q)bash -eo pipefail -c ' \
		source ./scripts/lib/build-ui.sh; \
		if [[ "$(UNAME_S)" == "Darwin" ]]; then \
			identity="$$1"; \
			if [[ -z "$$identity" ]]; then identity="$$(bash ./scripts/macos-codesign-identity.sh find)"; fi; \
			if [[ -z "$$identity" ]]; then identity="-"; fi; \
			ui_codesign --force --sign "$$identity" ~/Applications/attn.app/Contents/MacOS/attnd; \
			ui_codesign --force --sign "$$identity" ~/Applications/attn.app/Contents/MacOS/attn; \
			ui_codesign --force --sign "$$identity" ~/Applications/attn.app/Contents/MacOS/attn-pty-host; \
			ui_codesign --force --sign "$$identity" ~/Applications/attn.app/Contents/MacOS/attn-module-check; \
			ui_codesign --force --sign "$$identity" ~/Applications/attn.app; \
			ui_row "signed" ok "~/Applications/attn.app" "$$identity"; \
		else \
			ui_row "sign-app" dim "macOS only"; \
		fi' _ "$(MACOS_CODESIGN_IDENTITY)"

release:
	./scripts/release.sh $(VERSION_TAG)

.PHONY: generate-prompts check-prompts prompt-editor test-prompt-editor
generate-prompts:
	$(Q)GOOS=$$(go env GOHOSTOS) GOARCH=$$(go env GOHOSTARCH) CGO_ENABLED=0 go run ./cmd/promptgen

PROMPT_READERS_BASE ?= origin/main

check-prompts:
	GOOS=$$(go env GOHOSTOS) GOARCH=$$(go env GOHOSTARCH) CGO_ENABLED=0 go run ./cmd/promptgen --check
	go run ./cmd/prompt-editor check
	go test ./internal/prompts ./internal/catalog
	go test -run 'TestModuleGuides|TestSurfaceGuide' ./internal/modules ./internal/surface
	./scripts/blood run promptreaders.main -- check "$(PROMPT_READERS_BASE)"

prompt-editor: $(PROMPT_EDITOR_BUNDLE)
	go run ./cmd/prompt-editor

test-prompt-editor: $(PROMPT_EDITOR_BUNDLE)
	go test ./cmd/prompt-editor ./cmd/promptgen ./internal/prompts
	go run ./cmd/prompt-editor check
	node cmd/prompt-editor/test/sheet.mjs
