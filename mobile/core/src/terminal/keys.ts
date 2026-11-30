export const terminalKeys = ['Esc', 'Up', 'Down', 'Enter', '1', '2', '3', 'Tab', 'CtrlC', 'ShiftTab'] as const
export type TerminalKey = (typeof terminalKeys)[number]

export const keyBytes: Record<Exclude<TerminalKey, 'Up' | 'Down'>, string> = {
  Esc: '\x1b',
  Enter: '\r',
  '1': '1',
  '2': '2',
  '3': '3',
  Tab: '\t',
  CtrlC: '\x03',
  ShiftTab: '\x1b[Z',
}
