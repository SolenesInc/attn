export type Message = { id: string; text: string; user_words?: boolean; turn?: 'steer' | 'interrupt'; ring?: object }

export type Request = { id: string; kind: 'compact' } | ({ kind?: 'input' } & Message)

declare module 'claude-code' {
  interface PluginState {
    attn: {
      isTurnRunning: boolean
      turnId: string
      turnKeptGoing: boolean
      heldLines: string[]
      waitingLines: string[]
      stop: { turn: string; at: number }
      stopHoldMinutes: number
    }
  }
}
