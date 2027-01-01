package prompts

import "sort"

func Definitions() []Recipient {
	s := session
	s.Events = append(s.Events, gardenReadyEvent(), gardenRowEvent())
	s.Events = append(s.Events, feedbackEvents()...)
	change := TextField("change", "What moved: the Garden event kind, or the check move a check note records, such as \"check C4 rejected by c9b177e1\".")
	after := TextField("after", "The save number just before the first event the bell covers; blank for a bell stored before bells kept one.")
	s.Events = append(s.Events, On("garden-update", "inbox_content", "A watched seed moved; returned by the durable inbox.", Choose(Present(after),
		toolsOr(template("session.garden-update-tools", "content/session/garden-update-tools.md", seedID, change, after),
			template("session.garden-update", "content/session/garden-update.md", seedID, change, after)),
		toolsOr(template("session.garden-update-whole-tools", "content/session/garden-update-whole-tools.md", seedID, change),
			template("session.garden-update-whole", "content/session/garden-update-whole.md", seedID, change)))))
	recipients := append(append([]Recipient{s}, lifecycleRecipients()...), originRecipients()...)
	recipients = append(recipients, delegationPreferencesRecipient(), activityRecipient(), skillRecipient())
	recipients = append(recipients, workflowSkillRecipients()...)
	recipients = append(recipients, resourceRecipient(), annotationLabelRecipient(), evidenceRecipient(), askRecipient(), surfaceRecipient(), codeNavigationRecipient(), memoryRecipient())
	recipients = append(recipients, annotationRecipients()...)
	order := []string{"session", "crew", "chief", "delegation", "automation", "activity", "turn-classifier", "session-title", "editor-refine", "session-instructions", "attn-skill"}
	rank := func(id string) int {
		for i, name := range order {
			if name == id {
				return i
			}
		}
		return len(order)
	}
	sort.SliceStable(recipients, func(i, j int) bool { return rank(recipients[i].ID) < rank(recipients[j].ID) })
	return recipients
}
