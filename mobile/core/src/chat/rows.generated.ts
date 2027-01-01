export interface ChatAssistantRow {
    readonly _tag:       ChatAssistantRowTag;
    readonly at?:        number;
    readonly entry?:     number;
    readonly id:         string;
    readonly streaming?: boolean;
    readonly text:       string;
    [property: string]: unknown;
}

export type ChatAssistantRowTag = "assistant";

export interface ChatAttnRow {
    readonly _tag:  ChatAttnRowTag;
    readonly at?:   number;
    readonly entry: number;
    readonly from:  From;
    readonly id:    string;
    readonly text:  string;
    [property: string]: unknown;
}

export type ChatAttnRowTag = "attn";

export interface From {
    readonly id?:      string;
    readonly kind:     FromKind;
    readonly name:     string;
    readonly session?: string;
    [property: string]: unknown;
}

export type FromKind = "automation" | "session" | "seed" | "ask" | "attn";

export interface ChatCallRow {
    readonly _tag:      ChatCallRowTag;
    readonly approval?: Approval;
    readonly calls?:    { [key: string]: number };
    readonly can?:      ChatCallAct[];
    readonly command?:  Command;
    readonly diff?:     Diff;
    readonly entry:     number;
    readonly id:        string;
    readonly kind:      ChatCallRowKind;
    readonly ms?:       number;
    readonly name:      string;
    readonly output?:   Output;
    readonly server?:   string;
    readonly status:    ChatCallRowStatus;
    readonly subject?:  string;
    readonly summary?:  string;
    readonly to?:       number;
    readonly waiting?:  number;
    [property: string]: unknown;
}

export type ChatCallRowTag = "call";

export interface Approval {
    readonly choice?:   Choice;
    readonly choices?:  Array<number[]>;
    readonly command?:  string;
    readonly commands?: Array<string[]>;
    readonly pick?:     number;
    readonly reason?:   string;
    readonly rule?:     Rule;
    readonly state:     State;
    readonly words?:    string;
    [property: string]: unknown;
}

export type Choice = "now" | "session" | "always" | "refuse";

export interface Rule {
    readonly id:      string;
    readonly made_at: string;
    readonly made_in: string;
    readonly pattern: string;
    readonly scope:   Scope;
    readonly tool:    string;
    [property: string]: unknown;
}

export type Scope = "session" | "always";

export type State = "waiting" | "allowed" | "refused" | "cancelled";

export type ChatCallAct = "stop" | "background";

export interface Command {
    readonly text:       string;
    readonly truncated?: boolean;
    [property: string]: unknown;
}

export interface Diff {
    readonly added:      number;
    readonly patch:      string;
    readonly removed:    number;
    readonly truncated?: boolean;
    [property: string]: unknown;
}

export type ChatCallRowKind = "read" | "edit" | "execute" | "search" | "fetch" | "agent" | "plan" | "other";

export interface Output {
    readonly first_line?: number;
    readonly text:        string;
    readonly truncated?:  boolean;
    [property: string]: unknown;
}

export type ChatCallRowStatus = "running" | "done" | "failed" | "interrupted";

export interface ChatCardRow {
    readonly _tag:     ChatCardRowTag;
    readonly at?:      number;
    readonly entry:    number;
    readonly id:       string;
    readonly module:   string;
    readonly screen:   string;
    readonly subject?: unknown;
    readonly text:     string;
    [property: string]: unknown;
}

export type ChatCardRowTag = "card";

export interface ChatEndRow {
    readonly _tag:        ChatEndRowTag;
    readonly at?:         number;
    readonly entry:       number;
    readonly failure?:    Failure;
    readonly harness?:    string;
    readonly id:          string;
    readonly message?:    string;
    readonly ms?:         number;
    readonly notStarted?: boolean;
    readonly outcome:     Outcome;
    readonly rateLimit?:  RateLimit;
    readonly reason?:     string;
    [property: string]: unknown;
}

export type ChatEndRowTag = "end";

export interface Failure {
    readonly details?:   string;
    readonly kind:       FailureKind;
    readonly limit?:     string;
    readonly model?:     string;
    readonly no_model?:  boolean;
    readonly resets_at?: number;
    readonly steps:      ChatFailureStep[];
    readonly text:       string;
    [property: string]: unknown;
}

export type FailureKind = "signed_out" | "key_refused" | "no_credit" | "rate_limited" | "overloaded" | "model_not_offered" | "context_full" | "agent_exited" | "agent_silent" | "not_started" | "attn_failed" | "storage_failed" | "switch_failed" | "mode_failed" | "unknown";

export type ChatFailureStep = "sign_in" | "connect" | "switch_model" | "choose_model" | "compact" | "install" | "retry" | "details";

export type Outcome = "interrupted" | "failed" | "cut_short" | "no_reply";

export interface RateLimit {
    readonly name?:     string;
    readonly resetsAt?: number;
    [property: string]: unknown;
}

export interface ChatNoticeRow {
    readonly _tag:       ChatNoticeRowTag;
    readonly at?:        number;
    readonly author?:    Author;
    readonly entry:      number;
    readonly event:      Event;
    readonly failed?:    boolean;
    readonly id:         string;
    readonly reason?:    string;
    readonly requestId?: string;
    readonly text:       string;
    readonly withdrawn?: ChatWithdrawnInput[];
    [property: string]: unknown;
}

export type ChatNoticeRowTag = "notice";

export interface Author {
    readonly id:   string;
    readonly name: string;
    [property: string]: unknown;
}

export type Event = "interrupted" | "continued" | "model" | "compacted" | "reset" | "background" | "info" | "compacting" | "compaction_failed";

export interface ChatWithdrawnInput {
    readonly author:    Author;
    readonly input?:    string;
    readonly pictures?: ChatPicture[];
    readonly text:      string;
    [property: string]: unknown;
}

export interface ChatPicture {
    readonly height:     number;
    readonly id:         string;
    readonly media_type: string;
    readonly width:      number;
    [property: string]: unknown;
}

export interface ChatReasoningRow {
    readonly _tag:       ChatReasoningRowTag;
    readonly at?:        number;
    readonly entry?:     number;
    readonly id:         string;
    readonly streaming?: boolean;
    readonly text:       string;
    [property: string]: unknown;
}

export type ChatReasoningRowTag = "reasoning";

export interface ChatTurnRow {
    readonly _tag:  ChatTurnRowTag;
    readonly at?:   number;
    readonly entry: number;
    readonly id:    string;
    readonly ms?:   number;
    [property: string]: unknown;
}

export type ChatTurnRowTag = "turn";

export interface ChatUserRow {
    readonly _tag:      ChatUserRowTag;
    readonly ask?:      string;
    readonly at?:       number;
    readonly author?:   Author;
    readonly entry:     number;
    readonly id:        string;
    readonly note?:     string;
    readonly pictures?: ChatPicture[];
    readonly reaction?: string;
    readonly restored?: Restored;
    readonly text:      string;
    readonly versions?: number[];
    [property: string]: unknown;
}

export type ChatUserRowTag = "user";

export interface Restored {
    readonly after:   number;
    readonly changes: number;
    [property: string]: unknown;
}

export interface ChatWorkRow {
    readonly _tag:  ChatWorkRowTag;
    readonly calls: { [key: string]: number };
    readonly files: number;
    readonly from:  number;
    readonly id:    string;
    readonly ms?:   number;
    readonly to:    number;
    [property: string]: unknown;
}

export type ChatWorkRowTag = "work";

export interface ChatState {
    readonly background?:       ChatBackgroundTask[];
    readonly bot?:              boolean;
    readonly branches?:         number;
    readonly commands?:         ChatSlashCommand[];
    readonly compaction?:       Compaction;
    readonly compactThreshold?: number;
    readonly context?:          number;
    readonly contextWindow?:    number;
    readonly inbox?:            ChatQueuedInput[];
    readonly limits?:           Limit[];
    readonly model?:            Model;
    readonly permission?:       Permission;
    readonly pick_failure?:     Failure;
    readonly place?:            number;
    readonly silent?:           boolean;
    readonly since?:            number;
    readonly status:            ChatStateStatus;
    readonly stoppingSince?:    number;
    readonly stopTarget?:       StopTarget;
    readonly tokens?:           number;
    readonly weeklyLimit?:      Limit;
    readonly writesNotes?:      boolean;
    [property: string]: unknown;
}

export interface ChatBackgroundTask {
    readonly call?:        string;
    readonly can?:         ChatCallAct[];
    readonly description?: string;
    readonly id:           string;
    readonly kind:         BackgroundKind;
    readonly since?:       number;
    [property: string]: unknown;
}

export type BackgroundKind = "command" | "agent" | "other";

export interface ChatSlashCommand {
    readonly description?: string;
    readonly hint?:        string;
    readonly kind?:        CommandKind;
    readonly name:         string;
    [property: string]: unknown;
}

export type CommandKind = "command" | "skill";

export type Compaction = "idle" | "full" | "request" | "return";

export interface ChatQueuedInput {
    readonly author?:   Author;
    readonly from?:     From;
    readonly input?:    string;
    readonly pictures?: ChatPicture[];
    readonly steer:     boolean;
    readonly text:      string;
    [property: string]: unknown;
}

export interface Limit {
    readonly minutes?:  number;
    readonly name:      string;
    readonly percent:   number;
    readonly resets_at: number;
    readonly serves:    string[];
    [property: string]: unknown;
}

export interface Model {
    readonly effort?: string;
    readonly harness: string;
    readonly model?:  string;
    [property: string]: unknown;
}

export interface Permission {
    readonly mode:  Mode;
    readonly modes: Mode[];
    [property: string]: unknown;
}

export type Mode = "accept_edits" | "auto" | "yolo";

export type ChatStateStatus = "idle" | "working" | "compacting";

export interface StopTarget {
    readonly conversation: string;
    readonly entry:        number;
    [property: string]: unknown;
}

export interface ChatStopTarget {
    readonly conversation: string;
    readonly entry:        number;
    [property: string]: unknown;
}
