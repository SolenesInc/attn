package prompts

func memoryRecipient() Recipient {
	return Recipient{ID: "memory",
		Description: "An agent whose programs Linux or attn ended for their memory.",
		Events:      []Event{memoryHitEvent()}}
}

func memoryHitEvent() Event {
	program := TextField("program", "The largest program that ended. Empty when the kernel's log cannot be read.")
	size := TextField("size", "The memory that program held, such as 41 GB.")
	count := TextField("count", "How many programs ended.")
	several := Enabled(FlagField("several", "More than one program ended."))
	limit := TextField("limit", "The limit that was met, such as 48 GB. Empty when the whole machine ran out of memory.")
	disks := TextField("disks", "What the agent's files on memory disks hold. Empty when that is next to nothing.")
	most := TextField("most", "The most that one agent can be allowed. Empty when more would not help.")
	session := TextField("session", "The short session id whose limit can be raised: the agent's, or the terminal's.")
	inTerminal := Enabled(FlagField("in_terminal", "The programs ran in a terminal that the agent opened, which has a limit of its own."))
	onServer := Enabled(FlagField("on_server", "The agent shares its limit with the others on its server."))
	placed := func(what Node) Node {
		return Choose(inTerminal,
			Join(" ", what, template("memory.in-terminal", "content/memory/in-terminal.md", session)),
			Choose(onServer, Join(" ", what, Use("memory.on-server", "content/memory/on-server.md")), what))
	}
	many := placed(template("memory.many", "content/memory/many.md", count))
	what := Choose(Present(program),
		Choose(several,
			Join(", ", many, template("memory.largest", "content/memory/largest.md", program, size)),
			placed(template("memory.one-known", "content/memory/one-known.md", program, size))),
		Choose(several, many, placed(Use("memory.one", "content/memory/one.md"))))
	why := Choose(Enabled(FlagField("shared", "All agents of the machine together met their limit.")),
		template("memory.why-shared", "content/memory/why-shared.md", limit),
		Choose(Present(limit),
			Choose(inTerminal,
				template("memory.why-terminal", "content/memory/why-terminal.md", limit),
				Choose(onServer,
					template("memory.why-server", "content/memory/why-server.md", limit),
					template("memory.why-agent", "content/memory/why-agent.md", limit))),
			Use("memory.why-machine", "content/memory/why-machine.md")))
	return On("hit", "inbox_content", "A notice to an agent after Linux or attn ended programs of it, from rust/attnd/machines/src/agent_memory_hits.rs.",
		Join("\n\n",
			Choose(Enabled(FlagField("by_attn", "attn ended them, on a machine whose kernel limits no agent.")),
				Use("memory.hit-by-attn", "content/memory/hit-by-attn.md", Bind("what", what), Bind("why", why)),
				Use("memory.hit", "content/memory/hit.md", Bind("what", what), Bind("why", why))),
			When(Present(disks), Use("memory.disks", "content/memory/disks.md", Bind("size", Input(disks)))),
			When(Present(most), toolsOr(
				template("memory.more-tools", "content/memory/more-tools.md", most, session),
				template("memory.more", "content/memory/more.md", most, session)))))
}
