--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local CARET_DOWN = "\u{f0d7}"
local CARET_RIGHT = "\u{f0da}"
local POP_OUT = "\u{f08e}"
local CHECK = "\u{f00c}"
local MERGE = "\u{f419}"
local BELL_SLASH = "\u{f1f6}"
local PERSON = "\u{f007}"
local BAN = "\u{f05e}"
local CLOCK = "\u{f017}"

local CI_COLOR: { [string]: string } = {
	success = "success",
	failure = "error",
	pending = "warning",
}

local QUEUE_COLOR: { [string]: string } = {
	MERGEABLE = "success",
	UNMERGEABLE = "error",
	LOCKED = "warning",
}

local prs = from_attn.list("pull_requests", {
	order = function(pr)
		local section = if pr.role == "author" then "yours" else "review"
		return { section, pr.index or 0, pr.id }
	end,
})

local folded: { [string]: boolean } = {}
local active_key: string? = nil
local last_idx: number = 1
local busy: { [string]: boolean } = {}
local notice: string? = nil

type Stop = {
	key: string,
	kind: string,
	pr: any?,
	repo: string?,
}

local function control_button(key: string, label: string, help: string, glyph: string, press)
	return ui.row({
		key = key,
		w = 22,
		h = 22,
		center = true,
		radius = 4,
		hover = "hover",
		role = "button",
		label = label,
		help = help,
		onPress = press,
	}, {
		ui.text(glyph, { size = 12, color = "text-2" }),
	})
end

local function tag(key: string, label: string, fill: string, color: string, help: string?)
	return ui.row({
		key = key,
		px = 6,
		py = 1,
		radius = 4,
		fill = fill,
		role = "status",
		label = label,
		help = help,
	}, {
		ui.text(label, { size = 11, color = color }),
	})
end

local function report(result)
	if result.outcome == "ok" then
		notice = nil
	else
		notice = result.reason or "attn did not answer"
	end
end

local function refresh_prs()
	report(attn.run("pr.refresh"))
end

local function open_pr(pr)
	report(attn.run("pr.open", { id = pr.id }))
end

local function new_session(pr, anchor: string)
	report(attn.run("pr.newSession", { id = pr.id, anchor = anchor }))
end

local function choose_harness(pr, anchor: string)
	report(attn.run("pr.chooseHarness", { id = pr.id, anchor = anchor }))
end

local function approve_pr(pr)
	local k = "approve:" .. pr.id
	if busy[k] then
		return
	end
	busy[k] = true
	report(attn.run("pr.approve", { id = pr.id }))
	busy[k] = nil
end

local function merge_pr(pr, anchor: string)
	report(attn.run("pr.merge", { id = pr.id, anchor = anchor }))
end

local function mute_pr(pr)
	report(attn.run("pr.mute", { id = pr.id }))
end

local function mute_author(pr)
	if pr.author and pr.author ~= "" then
		report(attn.run("pr.muteAuthor", { author = pr.author }))
	end
end

local function mute_repo(repo: string)
	report(attn.run("pr.muteRepo", { repo = repo }))
end

local function build_pr_row(pr, indented: boolean, selected: boolean)
	local row_key = "pr." .. pr.id
	local new_key = row_key .. ".new"
	local harness_key = row_key .. ".harness"
	local approve_key = row_key .. ".approve"
	local merge_key = row_key .. ".merge"
	local mute_key = row_key .. ".mute"
	local mute_author_key = row_key .. ".mute-author"

	local title_color = if pr.settled then "text-2" else "text"
	local title_parts = {
		ui.text(pr.heading, { key = row_key .. ".heading", size = 13, color = "text-3" }),
	}
	if pr.host and pr.host ~= "" then
		table.insert(title_parts, tag(row_key .. ".host", string.lower(pr.host), "elevated", "text-3", nil))
	end
	table.insert(title_parts, ui.text(pr.title, {
		key = row_key .. ".title",
		size = 13,
		color = title_color,
		grow = 1,
		shrink = true,
		truncate = true,
	}))

	local controls = {
		control_button(new_key, "New worktree session", "New worktree session  N", POP_OUT, function()
			new_session(pr, new_key)
		end),
		control_button(harness_key, "Choose the harness for a new worktree session", "Choose harness  H", CARET_DOWN, function()
			choose_harness(pr, new_key)
		end),
		control_button(
			approve_key,
			if busy["approve:" .. pr.id] then "Approving" else "Approve",
			"Approve  A",
			if busy["approve:" .. pr.id] then "…" else CHECK,
			function()
				approve_pr(pr)
			end
		),
		control_button(merge_key, "Merge", "Merge  M", MERGE, function()
			merge_pr(pr, "prs.keys")
		end),
		control_button(mute_key, "Mute this PR", "Mute this PR  U", BELL_SLASH, function()
			mute_pr(pr)
		end),
	}
	if pr.author and pr.author ~= "" then
		local author_label = "Mute all PRs by " .. pr.author
		table.insert(controls, control_button(mute_author_key, author_label, author_label .. "  T", PERSON, function()
			mute_author(pr)
		end))
	end

	local asides = {}
	if pr.updated then
		table.insert(asides, tag(row_key .. ".updated", "Updated", "selected", "accent", "New commits/comments since your last visit"))
	end
	if pr.approved then
		table.insert(asides, ui.text("✓", {
			key = row_key .. ".approved",
			size = 12,
			color = "success",
			role = "status",
			label = "Approved",
			help = "You approved this PR",
		}))
	end
	if pr.queue_said and pr.queue_said ~= "" then
		local q_color = (pr.queue_state and QUEUE_COLOR[pr.queue_state]) or "text-2"
		table.insert(asides, tag(row_key .. ".queue", pr.queue_said, "elevated", q_color, nil))
	end
	if pr.ci and pr.ci ~= "" then
		local dot_color = CI_COLOR[pr.ci] or "text-3"
		table.insert(asides, ui.box({
			key = row_key .. ".ci",
			w = 7,
			h = 7,
			radius = 4,
			fill = dot_color,
			role = "status",
			label = "CI " .. pr.ci,
			help = "CI " .. pr.ci,
		}))
	end
	if pr.reason and pr.reason ~= "" then
		table.insert(asides, tag(row_key .. ".reason", pr.reason, "elevated", "text-2", nil))
	end

	local parts = {
		ui.text(pr.role_mark or "", {
			key = row_key .. ".role",
			size = 12,
			color = "text",
			role = "img",
			label = pr.role_said or "",
		}),
		ui.row({ key = row_key .. ".words", grow = 1, minW = 0, gap = 6, align = "center" }, title_parts),
		ui.row({ key = row_key .. ".controls", gap = 2, align = "center", revealOnHover = true }, controls),
	}
	if #asides > 0 then
		table.insert(parts, ui.row({ key = row_key .. ".asides", gap = 6, align = "center" }, asides))
	end

	return ui.row({
		key = row_key,
		w = "full",
		h = 30,
		pl = if indented then 20 else 8,
		pr = 8,
		gap = 8,
		align = "center",
		radius = 6,
		hoverGroup = true,
		hover = "hover",
		fill = if selected then "selected" else nil,
		role = "listitem",
		label = pr.heading .. ": " .. pr.title,
		help = "Open " .. pr.heading .. " on GitHub",
		onPress = function()
			active_key = row_key
			open_pr(pr)
		end,
	}, parts)
end

local function build_repo_head(repo: string, name: string, count: number, is_folded: boolean, selected: boolean)
	local head_key = "repo." .. repo
	local mute_key = head_key .. ".mute"
	return ui.row({
		key = head_key,
		w = "full",
		h = 28,
		px = 8,
		gap = 6,
		align = "center",
		radius = 6,
		hover = "hover",
		fill = if selected then "selected" else nil,
		role = "button",
		label = name .. ", " .. tostring(count) .. " review",
		onPress = function()
			active_key = head_key
			folded[repo] = not is_folded
		end,
	}, {
		ui.text(if is_folded then CARET_RIGHT else CARET_DOWN, { size = 11, color = "text-3" }),
		ui.text(name, { key = head_key .. ".name", size = 13, weight = "semibold", color = "text", grow = 1, shrink = true, truncate = true }),
		ui.row({ key = head_key .. ".count", px = 6, py = 1, radius = 4, fill = "elevated" }, {
			ui.text(tostring(count) .. " review", { size = 11, color = "text-2", tabular = true }),
		}),
		control_button(mute_key, "Mute all PRs from this repo", "Mute all PRs from this repo  P", BAN, function()
			mute_repo(repo)
		end),
	})
end

local function collect_stops(yours, repo_order, repo_groups): { Stop }
	local stops: { Stop } = {}
	for _, pr in ipairs(yours) do
		table.insert(stops, { key = "pr." .. pr.id, kind = "pr", pr = pr })
	end
	for _, repo in ipairs(repo_order) do
		table.insert(stops, { key = "repo." .. repo, kind = "repo", repo = repo })
		if not folded[repo] then
			for _, pr in ipairs(repo_groups[repo].rows) do
				table.insert(stops, { key = "pr." .. pr.id, kind = "pr", pr = pr, repo = repo })
			end
		end
	end
	return stops
end

local function find_stop(stops: { Stop }, key: string?): number?
	if not key then
		return nil
	end
	for i, stop in ipairs(stops) do
		if stop.key == key then
			return i
		end
	end
	return nil
end

return {
	render = function()
		local polling_off = from_attn.read.value("pull_requests_meta", "polling_off")
		local rate_limited = from_attn.read.value("pull_requests_meta", "rate_limited_until")
		local yours = prs:items("yours")
		local review = prs:items("review")

		local repo_order: { string } = {}
		local repo_groups: { [string]: { name: string, rows: { any } } } = {}
		for _, pr in ipairs(review) do
			local g = repo_groups[pr.repo]
			if not g then
				g = { name = pr.repo_name or pr.repo, rows = {} }
				repo_groups[pr.repo] = g
				table.insert(repo_order, pr.repo)
			end
			table.insert(g.rows, pr)
		end

		local stops = collect_stops(yours, repo_order, repo_groups)
		local at = find_stop(stops, active_key)
		if at then
			last_idx = at
		elseif active_key then
			local clamped = math.min(last_idx, #stops)
			active_key = if clamped >= 1 then stops[clamped].key else nil
			at = if active_key then clamped else nil
		end

		local header_parts = {
			ui.row({ key = "prs.head.spacer", grow = 1 }, {}),
		}
		if rate_limited and rate_limited ~= "" then
			table.insert(header_parts, ui.row({
				key = "prs.rate-limit",
				px = 8,
				py = 3,
				gap = 6,
				radius = 6,
				fill = "selected",
				align = "center",
				role = "status",
				label = "GitHub rate limited",
			}, {
				ui.text(CLOCK, { size = 11, color = "accent" }),
				ui.text("GitHub rate limited", { size = 12, color = "accent" }),
			}))
		end
		table.insert(header_parts, ui.button({
			icon = "refresh",
			key = "refresh",
			label = "Refresh PRs",
			onPress = refresh_prs,
		}))

		local body = {
			ui.row({ key = "prs.head", w = "full", align = "center", gap = 8 }, header_parts),
		}

		if notice and notice ~= "" then
			table.insert(body, ui.row({
				key = "prs.notice",
				w = "full",
				px = 10,
				py = 6,
				gap = 8,
				radius = 6,
				fill = "elevated",
				align = "center",
				role = "status",
				label = notice,
			}, {
				ui.text(notice, { key = "prs.notice.text", size = 12, color = "error", grow = 1, shrink = true }),
				ui.row({
					key = "prs.notice.dismiss",
					w = 20,
					h = 20,
					center = true,
					radius = 4,
					hover = "hover",
					role = "button",
					label = "Dismiss error",
					onPress = function()
						notice = nil
					end,
				}, {
					ui.text("×", { size = 13, color = "text-2" }),
				}),
			}))
		end

		if polling_off and polling_off ~= "" then
			table.insert(body, ui.text(polling_off, {
				key = "prs.polling-off",
				size = 13,
				color = "text-2",
				role = "status",
				label = polling_off,
			}))
		elseif #yours == 0 and #review == 0 then
			table.insert(body, ui.text("No PRs need attention", {
				key = "prs.empty",
				size = 13,
				color = "text-2",
				role = "status",
				label = "No PRs need attention",
			}))
		else
			if #yours > 0 then
				local yours_rows = {
					ui.row({ key = "prs.yours.head", w = "full", align = "center", gap = 8, pb = 2 }, {
						ui.text("Yours", { size = 14, weight = "semibold", color = "text" }),
						ui.text(tostring(#yours), { key = "prs.yours.count", size = 12, mono = true, tabular = true, color = "text-3" }),
					}),
				}
				for _, pr in ipairs(yours) do
					local row_key = "pr." .. pr.id
					table.insert(yours_rows, build_pr_row(pr, false, active_key == row_key))
				end
				table.insert(body, ui.col({ key = "prs.yours", w = "full", gap = 2, role = "group", label = "Yours" }, yours_rows))
			end

			if #review > 0 then
				local review_parts = {
					ui.row({ key = "prs.review.head", w = "full", align = "center", gap = 8, pb = 2 }, {
						ui.text("Review requested", { size = 14, weight = "semibold", color = "text" }),
						ui.text(tostring(#review), { key = "prs.review.count", size = 12, mono = true, tabular = true, color = "text-3" }),
					}),
				}
				for _, repo in ipairs(repo_order) do
					local g = repo_groups[repo]
					local is_folded = folded[repo] == true
					local head_key = "repo." .. repo
					local repo_parts = {
						build_repo_head(repo, g.name, #g.rows, is_folded, active_key == head_key),
					}
					if not is_folded then
						for _, pr in ipairs(g.rows) do
							local row_key = "pr." .. pr.id
							table.insert(repo_parts, build_pr_row(pr, true, active_key == row_key))
						end
					end
					table.insert(review_parts, ui.col({
						key = "group." .. repo,
						w = "full",
						gap = 2,
						role = "group",
						label = g.name,
					}, repo_parts))
				end
				table.insert(body, ui.col({ key = "prs.review", w = "full", gap = 6, role = "group", label = "Review requested" }, review_parts))
			end
		end

		local function move(delta: number)
			if #stops == 0 then
				return
			end
			local cur = find_stop(stops, active_key)
			local next_idx = if cur == nil
				then (if delta > 0 then 1 else #stops)
				else math.max(1, math.min(#stops, cur + delta))
			active_key = stops[next_idx].key
			attn.scrollIntoView(stops[next_idx].key)
		end

		return ui.keys({
			key = "prs.keys",
			autofocus = true,
			keys = {
				{ "j", "next row" },
				{ "k", "previous row" },
				{ "Down", "next row" },
				{ "Up", "previous row" },
				{ "Enter", "open pull request or fold repository" },
				{ "Left", "fold repository" },
				{ "Right", "unfold repository" },
				{ "n", "new worktree session" },
				{ "h", "choose harness for new worktree session" },
				{ "a", "approve pull request" },
				{ "m", "merge pull request" },
				{ "u", "mute pull request" },
				{ "t", "mute author" },
				{ "p", "mute repository" },
				{ "r", "refresh pull requests" },
			},
			onKey = function(e)
				if e.name == "j" or e.name == "Down" then
					move(1)
					return
				elseif e.name == "k" or e.name == "Up" then
					move(-1)
					return
				elseif e.name == "r" then
					refresh_prs()
					return
				end

				local cur = find_stop(stops, active_key)
				if not cur then
					return
				end
				local stop = stops[cur]

				if stop.kind == "repo" and stop.repo then
					if e.name == "Enter" then
						folded[stop.repo] = not (folded[stop.repo] == true)
					elseif e.name == "Left" then
						folded[stop.repo] = true
					elseif e.name == "Right" then
						folded[stop.repo] = false
					elseif e.name == "p" then
						mute_repo(stop.repo)
					end
					return
				end

				if stop.kind == "pr" and stop.pr then
					local pr = stop.pr
					local row_key = "pr." .. pr.id
					if e.name == "Enter" then
						open_pr(pr)
					elseif e.name == "n" then
						new_session(pr, row_key)
					elseif e.name == "h" then
						choose_harness(pr, row_key)
					elseif e.name == "a" then
						approve_pr(pr)
					elseif e.name == "m" then
						merge_pr(pr, "prs.keys")
					elseif e.name == "u" then
						mute_pr(pr)
					elseif e.name == "t" then
						mute_author(pr)
					elseif e.name == "Left" and stop.repo then
						folded[stop.repo] = true
						active_key = "repo." .. stop.repo
					end
				end
			end,
		}, {
			ui.col({ key = "prs.scroll", grow = 1, w = "full", h = "full", scrollY = true, pad = 16, gap = 12 }, body),
		})
	end,
}
