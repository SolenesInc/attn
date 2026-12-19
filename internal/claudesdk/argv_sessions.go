package claudesdk

import "encoding/json"

type sessionsState struct{}

type SessionStore struct{}

type SessionStoreFlush = json.RawMessage

func argvContinue(o *Options) []string { return nil }

func argvResume(o *Options) []string { return nil }

func argvForkSession(o *Options) []string { return nil }

func argvResumeSessionAt(o *Options) []string { return nil }

func argvResumeDropsTurn(o *Options) []string { return nil }

func argvNoSessionPersistence(o *Options) []string { return nil }

func argvSessionId(o *Options) []string { return nil }

func refuseSessions(o *Options) error { return nil }
