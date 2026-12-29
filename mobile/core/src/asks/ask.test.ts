import { describe, expect, it } from 'vitest'
import {
  activeAskAttachments,
  blankAnswer,
  draftAnswers,
  draftDismisses,
  draftNoteAttachments,
  draftSendable,
  emptyAnswer,
  emptyDraft,
  type AskAttachment,
  type Draft,
  type PhoneAsk,
  type Question,
} from './ask'

const makeQuestion = (overrides: Partial<Question> & Pick<Question, 'key' | 'kind'>): Question => ({
  prompt: overrides.key,
  context: null,
  choices: [],
  recommended: null,
  default: null,
  when: [],
  number: null,
  ...overrides,
})

const makeAsk = (questions: ReadonlyArray<Question>): PhoneAsk => ({
  id: 'a-1',
  sessionId: 's-1',
  subject: 'Need files',
  parts: questions.map((question) => ({ markdown: null, question, amendedAt: null })),
  createdAt: 0,
  seedSlug: null,
  seedTitle: null,
  crewMember: null,
  bot: null,
  chief: false,
  stranded: false,
  re: null,
  reply: null,
  tooLarge: null,
  files: [],
  commands: [],
  runsAt: null,
  commandBlocks: null,
})

const attachment = (
  id: string,
  status: AskAttachment['status'] = 'ready',
  more: Partial<AskAttachment> = {},
): AskAttachment => ({
  id,
  name: `${id}.png`,
  size: 2048,
  mediaType: 'image/png',
  isImage: true,
  localUri: `file:///uploads/${id}.png`,
  status,
  progress: status === 'ready' ? 2048 : 512,
  error: status === 'failed' ? 'upload failed' : null,
  ...more,
})

describe('ask draft attachments for file questions and notes', () => {
  it('makes a file question sendable once ready, marks it non-blank, and blocks send while uploading or failed', () => {
    const ask = makeAsk([makeQuestion({ key: 'shot', kind: 'file' })])

    expect(blankAnswer(emptyAnswer('shot'))).toBe(true)
    expect(draftSendable(ask, emptyDraft)).toBe(false)
    expect(draftAnswers(ask, emptyDraft)).toEqual([])

    const uploading: Draft = {
      ...emptyDraft,
      answers: { shot: { ...emptyAnswer('shot'), attachments: [attachment('a1', 'uploading')] } },
    }
    expect(blankAnswer(uploading.answers.shot!)).toBe(false)
    expect(draftSendable(ask, uploading)).toBe(false)
    expect(draftAnswers(ask, uploading)).toEqual([])

    const failed: Draft = {
      ...emptyDraft,
      answers: {
        shot: {
          ...emptyAnswer('shot'),
          attachments: [attachment('a1', 'ready'), attachment('a2', 'failed')],
        },
      },
    }
    expect(draftSendable(ask, failed)).toBe(false)

    const ready: Draft = {
      ...emptyDraft,
      answers: {
        shot: {
          ...emptyAnswer('shot'),
          attachments: [attachment('a1', 'ready'), attachment('a2', 'ready')],
        },
      },
    }
    expect(draftSendable(ask, ready)).toBe(true)
    expect(draftAnswers(ask, ready)).toEqual([{ key: 'shot', picked: [], attachments: ['a1', 'a2'] }])
  })

  it('makes a tell reply note sendable with ready attachments, prevents dismissal, and blocks send while active note uploads are pending or failed', () => {
    const tell = makeAsk([])

    expect(draftDismisses(tell, emptyDraft)).toBe(true)
    expect(draftSendable(tell, emptyDraft)).toBe(false)
    expect(draftNoteAttachments(emptyDraft)).toEqual([])

    const uploadingNote: Draft = {
      ...emptyDraft,
      note: 'Here is the log',
      attachments: [attachment('n1', 'uploading')],
    }
    expect(draftDismisses(tell, uploadingNote)).toBe(false)
    expect(draftSendable(tell, uploadingNote)).toBe(false)
    expect(draftNoteAttachments(uploadingNote)).toEqual([])

    const failedNote: Draft = {
      ...emptyDraft,
      attachments: [attachment('n1', 'failed')],
    }
    expect(draftDismisses(tell, failedNote)).toBe(false)
    expect(draftSendable(tell, failedNote)).toBe(false)

    const readyNoteOnly: Draft = {
      ...emptyDraft,
      attachments: [attachment('n1', 'ready'), attachment('n2', 'ready')],
    }
    expect(draftDismisses(tell, readyNoteOnly)).toBe(false)
    expect(draftSendable(tell, readyNoteOnly)).toBe(true)
    expect(draftNoteAttachments(readyNoteOnly)).toEqual(['n1', 'n2'])
  })

  it('follows activeQuestions for conditional file questions so hidden answers neither send files nor block valid answers', () => {
    const ask = makeAsk([
      makeQuestion({
        key: 'mode',
        kind: 'one',
        choices: [
          { label: 'Skip', description: null },
          { label: 'Attach', description: null },
        ],
      }),
      makeQuestion({
        key: 'proof',
        kind: 'file',
        when: [{ key: 'mode', op: 'eq', value: 'Attach' }],
      }),
    ])

    const hiddenReadyAlone: Draft = {
      ...emptyDraft,
      answers: {
        proof: { ...emptyAnswer('proof'), attachments: [attachment('p1', 'ready')] },
      },
    }
    expect(draftAnswers(ask, hiddenReadyAlone)).toEqual([])
    expect(draftSendable(ask, hiddenReadyAlone)).toBe(false)
    expect(activeAskAttachments(ask, hiddenReadyAlone)).toEqual([])

    const hiddenFailedWithValidChoice: Draft = {
      ...emptyDraft,
      answers: {
        mode: { ...emptyAnswer('mode'), picked: ['Skip'] },
        proof: {
          ...emptyAnswer('proof'),
          attachments: [attachment('p1', 'uploading'), attachment('p2', 'failed')],
        },
      },
    }
    expect(draftAnswers(ask, hiddenFailedWithValidChoice)).toEqual([{ key: 'mode', picked: ['Skip'] }])
    expect(draftSendable(ask, hiddenFailedWithValidChoice)).toBe(true)
    expect(activeAskAttachments(ask, hiddenFailedWithValidChoice)).toEqual([])

    const shownFailed: Draft = {
      ...hiddenFailedWithValidChoice,
      answers: {
        ...hiddenFailedWithValidChoice.answers,
        mode: { ...emptyAnswer('mode'), picked: ['Attach'] },
      },
    }
    expect(draftSendable(ask, shownFailed)).toBe(false)
    expect(activeAskAttachments(ask, shownFailed).map((item) => item.id)).toEqual(['p1', 'p2'])

    const shownReady: Draft = {
      ...emptyDraft,
      answers: {
        mode: { ...emptyAnswer('mode'), picked: ['Attach'] },
        proof: { ...emptyAnswer('proof'), attachments: [attachment('p1', 'ready')] },
      },
    }
    expect(draftSendable(ask, shownReady)).toBe(true)
    expect(draftAnswers(ask, shownReady)).toEqual([
      { key: 'mode', picked: ['Attach'] },
      { key: 'proof', picked: [], attachments: ['p1'] },
    ])
  })

  it('omits attachments from non-file question answers', () => {
    const ask = makeAsk([
      makeQuestion({
        key: 'choice',
        kind: 'one',
        choices: [{ label: 'Yes', description: null }],
      }),
    ])
    const draft: Draft = {
      ...emptyDraft,
      answers: {
        choice: {
          ...emptyAnswer('choice'),
          picked: ['Yes'],
          attachments: [attachment('stray', 'ready')],
        },
      },
    }
    expect(draftAnswers(ask, draft)).toEqual([{ key: 'choice', picked: ['Yes'] }])
  })
})
