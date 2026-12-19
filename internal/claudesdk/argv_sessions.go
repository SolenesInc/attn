package claudesdk

import "encoding/json"

type sessionsState struct{}

type SessionStore struct{}

type SessionStoreFlush = json.RawMessage

func argvContinue(o *Options) []string {
	if o.Continue.Or(false) {
		return []string{"--continue"}
	}
	return nil
}

func argvResume(o *Options) []string { return joinedUnlessEmpty("--resume", o.Resume) }

func argvForkSession(o *Options) []string {
	if o.ForkSession.Or(false) {
		return []string{"--fork-session"}
	}
	return nil
}

func argvResumeSessionAt(o *Options) []string {
	return joinedUnlessEmpty("--resume-session-at", o.ResumeSessionAt)
}

func argvResumeDropsTurn(o *Options) []string {
	if turn, ok := o.ResumeDropsTurn.Get(); ok {
		return []string{"--resume-drops-turn=" + turn}
	}
	return nil
}

func argvNoSessionPersistence(o *Options) []string {
	if persist, ok := o.PersistSession.Get(); ok && !persist {
		return []string{"--no-session-persistence"}
	}
	return nil
}

func argvSessionId(o *Options) []string { return joinedUnlessEmpty("--session-id", o.SessionID) }

func joinedUnlessEmpty(flag string, value Opt[string]) []string {
	if v := value.Or(""); v != "" {
		return []string{flag + "=" + v}
	}
	return nil
}

func refuseSessions(o *Options) error { return nil }
