export type Message = { id: string; text: string; user_words?: boolean; turn?: 'steer' | 'interrupt'; ring?: object }

export type Request = { id: string; kind: 'compact' } | { kind: 'end_hold'; turn: string } | ({ kind?: 'input' } & Message)

declare module 'claude-code' {
  interface PluginState {
    attn: {
      isTurnRunning: boolean
      turnId: string
      holdEnded: boolean
      heldLines: string[]
      usersWordsHeld: boolean
      graceMinutes: number
      waitingLines: string[]
      stop: { turn: string; at: number }
      stopHoldMinutes: number
    }
  }
}
