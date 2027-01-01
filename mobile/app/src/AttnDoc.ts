import type * as View from '@effect/ui/View'
import { Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import {
  mermaidCodesOfDoc,
  parseAttnDocTolerant,
  plainTextOfRuns,
  type Block,
  type JsonValue,
  type Mark,
  type ParseResult,
  type Run,
} from 'attn-phone-core/attndoc/codec'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import {
  mentionOf,
  mentionOfWhole,
  noIds,
  writtenIds,
  type Mention,
  type MentionedIds,
  type MentionIndex,
} from 'attn-phone-core/mentions'
import { type KnownMention, type MentionFont, MentionWords, type ShowMention } from './mentions'
import { AppMessage, type DiagramState } from './model'
import { LinkedText } from './Reference'
import { monospace } from './monospace'
import { pictureShape, pictureWidth, type H, type Palette } from './ui'
import { diagramPage, webView } from './WebView'

export type AttnDocContext = {
  readonly palette: Palette
  readonly dark: boolean
  readonly pairingId: string
  readonly profileId: string
  readonly live: boolean
  readonly canToggleTodo: boolean
  readonly seeds: ReadonlyArray<GardenSeed>
  readonly diagram: (code: string) => DiagramState
  readonly mention: ShowMention
  readonly mentions: MentionIndex | null
  readonly press: (href: string) => AppMessage
  /** Opens the note that a chip names by its path in the Notebook. */
  readonly openNote?: (path: string) => AppMessage
  readonly toggleOpen: (blockId: string, defaultCollapsed: boolean) => boolean
  readonly optimisticTodo: (blockId: string) => boolean | null
  readonly togglingTodo: boolean
}

type Inline = View.Content<AppMessage, any> | string
type BlockView = Exclude<
  Native.NoTextInput<AppMessage, any>,
  ReadonlyArray<unknown> | false | null | undefined
>

type TextAlign = 'left' | 'center' | 'right'

type TableColSpec = {
  readonly id: string
  readonly w: number
  readonly align: TextAlign
  readonly bg: string | null
}

// Measured against iPhone 390pt viewport minus 32pt page horizontal padding (358pt content measure).
const minTableColWidth = 88
const baseTableWidth = 320
const maxTableColWidth = 240

const codeSize = 14

const headingSizes: Readonly<Record<string, number>> = { h1: 22, h2: 19, h3: 17 }

const lightTextColors: Readonly<Record<string, string>> = {
  gray: '#6d6d68',
  muted: '#6d6d68',
  red: '#c0392b',
  orange: '#c46b14',
  yellow: '#9c7810',
  green: '#2d7a47',
  blue: '#2f6fe4',
  accent: '#2f6fe4',
  purple: '#7a45c6',
  pink: '#b83c7a',
}

const darkTextColors: Readonly<Record<string, string>> = {
  gray: '#9a9a94',
  muted: '#9a9a94',
  red: '#ef7766',
  orange: '#f0a050',
  yellow: '#e6c55c',
  green: '#6cc58a',
  blue: '#6b9cff',
  accent: '#6b9cff',
  purple: '#b993f5',
  pink: '#ec89b9',
}

const lightTintColors: Readonly<Record<string, string>> = {
  gray: '#eeeeea',
  red: '#fbe9e7',
  orange: '#fdf1e3',
  yellow: '#fcf7df',
  green: '#e8f5ec',
  blue: '#e9f1fc',
  purple: '#f1ecfb',
  pink: '#fbeaf3',
}

const darkTintColors: Readonly<Record<string, string>> = {
  gray: '#262624',
  red: '#3a2220',
  orange: '#3a2b1d',
  yellow: '#37321d',
  green: '#1e3326',
  blue: '#1e2a3d',
  purple: '#2d243c',
  pink: '#3a2230',
}

const hexColorPattern = /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i

const resolveTextColor = (token: string | null, dark: boolean): string | undefined => {
  if (!token) return undefined
  const key = token.trim().toLowerCase()
  const mapped = (dark ? darkTextColors : lightTextColors)[key]
  if (mapped) return mapped
  return hexColorPattern.test(key) ? token.trim() : undefined
}

const resolveTintColor = (token: string | null, dark: boolean): string | undefined => {
  if (!token) return undefined
  const key = token.trim().toLowerCase()
  const mapped = (dark ? darkTintColors : lightTintColors)[key]
  if (mapped) return mapped
  return hexColorPattern.test(key) ? token.trim() : undefined
}

const calloutStyle = (
  tone: string,
  dark: boolean,
  palette: Palette,
): { readonly border: string; readonly bg: string; readonly label: string } => {
  const normalized = tone.trim().toLowerCase()
  switch (normalized) {
    case 'tip':
    case 'success':
      return {
        border: palette.working,
        bg: (dark ? darkTintColors : lightTintColors)['green']!,
        label: normalized.toUpperCase(),
      }
    case 'warning':
    case 'caution':
      return {
        border: palette.waiting,
        bg: (dark ? darkTintColors : lightTintColors)['orange']!,
        label: normalized.toUpperCase(),
      }
    case 'danger':
    case 'important':
    case 'error':
      return {
        border: palette.error,
        bg: (dark ? darkTintColors : lightTintColors)['red']!,
        label: normalized.toUpperCase(),
      }
    default:
      return {
        border: palette.accent,
        bg: (dark ? darkTintColors : lightTintColors)['blue']!,
        label: (normalized || 'note').toUpperCase(),
      }
  }
}

const attrString = (blk: Block, key: string): string | null => {
  const val = blk.attrs?.[key]
  return typeof val === 'string' ? val : null
}

const attrNumber = (blk: Block, key: string): number | null => {
  const val = blk.attrs?.[key]
  return typeof val === 'number' && Number.isFinite(val) ? val : null
}

const attrBool = (blk: Block, key: string): boolean | null => {
  const val = blk.attrs?.[key]
  return typeof val === 'boolean' ? val : null
}

const asRecord = (val: JsonValue | undefined): Readonly<Record<string, JsonValue>> | null =>
  typeof val === 'object' && val !== null && !Array.isArray(val)
    ? (val as Readonly<Record<string, JsonValue>>)
    : null

const asAlign = (val: JsonValue | undefined): TextAlign | null =>
  val === 'left' || val === 'center' || val === 'right' ? val : null

const parseTableCols = (tbl: Block): ReadonlyArray<TableColSpec> => {
  const colOrderRaw = tbl.attrs?.['col_order']
  const colsMap = asRecord(tbl.attrs?.['cols'])
  const seen = new Set<string>()
  const ids: Array<string> = []
  const addId = (id: string) => {
    if (id === '' || seen.has(id)) return
    seen.add(id)
    ids.push(id)
  }
  if (Array.isArray(colOrderRaw)) {
    for (const item of colOrderRaw) {
      if (typeof item === 'string') addId(item)
    }
  }
  if (ids.length === 0) {
    for (const kid of tbl.kids ?? []) {
      if (kid.t !== 'tr') continue
      const tds = (kid.kids ?? []).filter((cell) => cell.t === 'td')
      tds.forEach((td, idx) => addId(attrString(td, 'col') ?? `c${idx + 1}`))
    }
  }
  return ids.map((id) => {
    const spec = asRecord(colsMap?.[id])
    const wRaw = spec?.['w']
    const w = typeof wRaw === 'number' && Number.isFinite(wRaw) && wRaw > 0 ? wRaw : 1
    const align = asAlign(spec?.['align']) ?? 'left'
    const bgRaw = spec?.['bg']
    const bg = typeof bgRaw === 'string' && bgRaw.trim() !== '' ? bgRaw : null
    return { id, w, align, bg }
  })
}

const computeColWidths = (cols: ReadonlyArray<TableColSpec>): ReadonlyArray<number> => {
  if (cols.length === 0) return []
  const sumW = cols.reduce((acc, col) => acc + col.w, 0)
  const neededWidth = cols.reduce(
    (max, col) => Math.max(max, Math.ceil((minTableColWidth * sumW) / col.w)),
    baseTableWidth,
  )
  const totalWidth = Math.min(neededWidth, cols.length * maxTableColWidth)
  return cols.map((col) => Math.max(minTableColWidth, Math.round((col.w / sumW) * totalWidth)))
}

const markArgString = (mark: Mark, index: number): string | null => {
  const value = mark.args[index]
  return typeof value === 'string' ? value : null
}

type ParsedAttnDoc = {
  readonly parsed: ParseResult
  readonly diagrams: ReadonlyArray<string>
  readonly ids: MentionedIds
}

const seedDocCache = new WeakMap<SeedDetail, ParsedAttnDoc>()
const seedIndexCache = new WeakMap<ReadonlyArray<GardenSeed>, ReadonlyMap<string, GardenSeed>>()

const naming: ReadonlySet<string> = new Set(['link', 'seed', 'session'])

/** The words of a doc, and what its links and chips name, as one text. */
const mentionTextOf = ({ blocks }: { readonly blocks: ReadonlyArray<Block> }): string => {
  const textOf = (block: Block): ReadonlyArray<string> => [
    (block.c ?? []).map(({ text }) => text).join(''),
    ...(block.c ?? []).flatMap(({ marks }) =>
      marks.filter(({ tag }) => naming.has(tag)).map((mark) => markArgString(mark, 0) ?? ''),
    ),
    ...(block.kids ?? []).flatMap(textOf),
  ]
  return blocks.flatMap(textOf).join('\n')
}

const readAttnDoc = (json: string): ParsedAttnDoc => {
  const parsed = parseAttnDocTolerant(json)
  return parsed.ok
    ? { parsed, diagrams: mermaidCodesOfDoc(parsed.doc), ids: writtenIds(mentionTextOf(parsed.doc), false) }
    : { parsed, diagrams: [], ids: noIds }
}

export const parsedSeedAttnDoc = (detail: SeedDetail): ParsedAttnDoc | null => {
  if (detail.bodyDocJson === null) return null
  const cached = seedDocCache.get(detail)
  if (cached !== undefined) return cached
  const entry = readAttnDoc(detail.bodyDocJson)
  seedDocCache.set(detail, entry)
  return entry
}

const seedIndexOf = (seeds: ReadonlyArray<GardenSeed>): ReadonlyMap<string, GardenSeed> => {
  const cached = seedIndexCache.get(seeds)
  if (cached !== undefined) return cached
  const map = new Map<string, GardenSeed>()
  for (const seed of seeds) map.set(seed.id, seed)
  seedIndexCache.set(seeds, map)
  return map
}

export const AttnDoc = (h: H, context: AttnDocContext, detail: SeedDetail) => {
  const entry = parsedSeedAttnDoc(detail)
  return entry === null ? null : AttnDocBody(h, context, entry.parsed)
}

let lastNote: { readonly text: string; readonly entry: ParsedAttnDoc } | null = null

export const parsedAttnDocText = (text: string): ParsedAttnDoc => {
  if (lastNote?.text !== text) lastNote = { text, entry: readAttnDoc(text) }
  return lastNote.entry
}

export const AttnDocBody = (h: H, context: AttnDocContext, parsed: ParseResult) => {
  const { palette, dark } = context
  if (!parsed.ok) {
    const message =
      parsed.reason === 'unsupported_version'
        ? `Update attn on your phone to view this attn doc (${parsed.detail}).`
        : `This attn doc could not be opened on the phone (${parsed.detail}).`
    return h.view
      .prop('testID', 'attndoc-fallback')
      .style({
        backgroundColor: palette.sunken,
        borderWidth: 1,
        borderColor: palette.line,
        borderRadius: 8,
        padding: 12,
      })
      .children(h.text.style({ fontSize: 14, color: palette.muted }).children(message))
  }

  let seedById: ReadonlyMap<string, GardenSeed> | null = null
  const resolveSeed = (id: string) => (seedById ??= seedIndexOf(context.seeds)).get(id)
  const bodyStyle = { fontSize: 15, lineHeight: 21, color: palette.text }

  const hrefOf = (run: Run | undefined): string | null => {
    const mark = run?.marks.findLast(({ tag }) => tag === 'link')
    return (mark && markArgString(mark, 0)) || null
  }

  const words = (key: string, shown: KnownMention, font: MentionFont, text: string) =>
    MentionWords(h, shown, font, text, [text]).key(key)

  const known = (mention: Mention | null): KnownMention | null => {
    const shown = mention && context.mention(mention)
    return shown?.status === 'known' ? shown : null
  }

  const textPieces = (text: string, key: string, font: MentionFont): ReadonlyArray<Inline> =>
    (context.mentions?.split(text) ?? [text]).map((piece, index) => {
      if (typeof piece === 'string') return piece
      const shown = known(piece.mention)
      return shown === null ? piece.text : words(`${key}/m${index}`, shown, font, piece.text)
    })

  const codePieces = (text: string, font: MentionFont): ReadonlyArray<Inline> => {
    const shown = known(mentionOfWhole(context.mentions, text))
    return [shown === null ? text : MentionWords(h, shown, { ...font, wordSize: codeSize }, text, [text])]
  }

  const renderRun = (
    run: Run,
    key: string,
    before: Run | undefined,
    font: MentionFont,
  ): Inline | ReadonlyArray<Inline> => {
    let bold = false
    let italic = false
    let strike = false
    let underline = false
    let code = false
    let textColor: string | undefined
    let bgColor: string | undefined
    let linkHref: string | null = null
    let chipMark: Mark | null = null

    for (const mark of run.marks) {
      switch (mark.tag) {
        case 'b':
          bold = true
          break
        case 'i':
          italic = true
          break
        case 's':
          strike = true
          break
        case 'u':
          underline = true
          break
        case 'code':
          code = true
          break
        case 'color':
          textColor = resolveTextColor(markArgString(mark, 0), dark)
          break
        case 'bg':
          bgColor = resolveTintColor(markArgString(mark, 0), dark)
          break
        case 'link': {
          const href = markArgString(mark, 0)
          if (href) linkHref = href
          break
        }
        case 'seed':
        case 'doc':
        case 'session':
        case 'pr':
        case 'crew':
          chipMark = mark
          break
        default:
          break
      }
    }

    if (chipMark !== null) {
      const target = markArgString(chipMark, 0) ?? ''
      const ownerProfile = markArgString(chipMark, 1)
      const fallback = run.text.trim() !== '' ? run.text : target
      const crossProfile = ownerProfile !== null && ownerProfile !== '' && ownerProfile !== context.profileId

      if (chipMark.tag === 'seed' && !crossProfile) {
        const resolved = resolveSeed(target)
        if (resolved) {
          const label =
            resolved.title.trim() !== '' ? `${resolved.id} · ${resolved.title.trim()}` : resolved.id
          return LinkedText(
            h,
            resolved.title || resolved.id,
            AppMessage.PressedSeed({ pairingId: context.pairingId, seedId: resolved.id }),
            { pairingId: context.pairingId, target: { kind: 'seed', id: resolved.id } },
          )
            .key(key)
            .prop('testID', 'attndoc-seed-chip')
            .prop('accessibilityRole', 'button')
            .style({
              color: palette.accent,
              backgroundColor: palette.sunken,
              fontWeight: '600',
            })
            .children(` ${label} `)
        }
      }

      if ((chipMark.tag === 'seed' || chipMark.tag === 'session') && !crossProfile) {
        const shown = context.mention({ kind: chipMark.tag, id: target })
        if (shown.status === 'known') return words(key, shown, font, fallback)
      }

      if (
        chipMark.tag === 'pr' &&
        !crossProfile &&
        (target.startsWith('https://') || target.startsWith('http://'))
      ) {
        return h.text
          .key(key)
          .prop('testID', 'attndoc-chip')
          .prop('accessibilityRole', 'link')
          .prop('accessibilityLabel', fallback)
          .prop('accessibilityHint', target)
          .style({ color: palette.accent, textDecorationLine: 'underline' })
          .on('press', () => AppMessage.PressedLink({ url: target }))
          .children(fallback)
      }

      const { openNote } = context
      if (chipMark.tag === 'doc' && !crossProfile && target !== '' && openNote !== undefined) {
        return h.text
          .key(key)
          .prop('testID', 'attndoc-chip')
          .prop('accessibilityRole', 'link')
          .prop('accessibilityLabel', fallback)
          .style({ color: palette.accent, textDecorationLine: 'underline' })
          .on('press', () => openNote(target))
          .children(fallback)
      }

      return h.text
        .key(key)
        .prop('testID', chipMark.tag === 'seed' ? 'attndoc-chip-fallback' : 'attndoc-chip')
        .style({
          color: palette.muted,
          backgroundColor: palette.sunken,
          fontWeight: '500',
        })
        .children(` ${fallback} `)
    }

    const mention = linkHref === null ? null : mentionOf(linkHref)
    const mentioned = mention && context.mention(mention)
    if (mentioned?.status === 'absent') linkHref = null

    const decoration =
      strike && underline
        ? 'underline line-through'
        : strike
          ? 'line-through'
          : underline || linkHref !== null
            ? 'underline'
            : undefined

    const style: Record<string, unknown> = {}
    if (bold) style['fontWeight'] = '700'
    if (italic) style['fontStyle'] = 'italic'
    if (decoration) style['textDecorationLine'] = decoration
    if (code) {
      style['fontFamily'] = monospace.fontFamily
      style['fontSize'] = codeSize
      style['color'] = palette.code
    }
    if (bgColor) style['backgroundColor'] = bgColor
    if (mentioned?.status === 'known') {
      delete style['textDecorationLine']
      if (strike) style['textDecorationLine'] = 'line-through'
      return h.text
        .key(key)
        .style(style)
        .children(
          MentionWords(
            h,
            hrefOf(before) === linkHref ? { ...mentioned, mark: null } : mentioned,
            font,
            run.text,
            [run.text],
          ),
        )
    }
    if (linkHref !== null) {
      style['color'] = textColor ?? palette.accent
      return h.text
        .key(key)
        .prop('accessibilityRole', 'link')
        .prop('accessibilityLabel', run.text)
        .prop('accessibilityHint', linkHref)
        .style(style)
        .on(
          'press',
          () => (mentioned?.status === 'unserved' ? mentioned.press : null) ?? context.press(linkHref),
        )
        .children(run.text)
    }
    if (textColor) style['color'] = textColor
    const pieces = code ? codePieces(run.text, font) : textPieces(run.text, key, font)
    if (Object.keys(style).length === 0) return pieces
    return [
      h.text
        .key(key)
        .style(style)
        .children(...pieces),
    ]
  }

  const renderRuns = (
    runs: ReadonlyArray<Run> | undefined,
    key: string,
    font: MentionFont = bodyStyle,
  ): ReadonlyArray<Inline> =>
    runs ? runs.flatMap((run, index) => renderRun(run, `${key}/r${index}`, runs[index - 1], font)) : []

  const renderCodeBox = (key: string, text: string, lang: string | null): BlockView =>
    h.view
      .key(key)
      .prop('testID', 'attndoc-code')
      .style({ backgroundColor: palette.sunken, borderRadius: 8, padding: 10, gap: 4 })
      .children(
        lang ? h.text.style({ ...monospace, fontSize: 11, color: palette.muted }).children(lang) : null,
        h.text
          .prop('selectable', true)
          .style({ ...monospace, fontSize: 13, color: palette.text })
          .children(text),
      )

  const renderDiagram = (key: string, code: string): BlockView => {
    const shown = context.diagram(code)
    switch (shown.status) {
      case 'rendered':
        return Pressable(h, { onPress: AppMessage.PressedDiagram({ svg: shown.svg }) })
          .key(key)
          .prop('testID', 'ask-diagram')
          .prop('accessibilityRole', 'imagebutton')
          .prop('accessibilityLabel', 'Open the diagram full screen')
          .style({
            ...pictureWidth(shown),
            backgroundColor: palette.surface,
            borderRadius: 8,
            overflow: 'hidden',
          })
          .children(
            h.view
              .prop('pointerEvents', 'none')
              .style(pictureShape(shown))
              .children(
                webView
                  .prop('html', diagramPage(shown.svg, palette.surface))
                  .style({ flex: 1, backgroundColor: palette.surface }),
              ),
          )
      case 'loading':
        return renderCodeBox(key, code, 'mermaid')
      case 'failed':
        return h.view
          .key(key)
          .style({ gap: 6 })
          .children(
            h.text
              .style({ ...bodyStyle, color: palette.error })
              .children(`Diagram failed to render: ${shown.message}`),
            renderCodeBox(`${key}/src`, code, 'mermaid'),
          )
    }
  }

  const renderTable = (blk: Block, key: string): BlockView => {
    const cols = parseTableCols(blk)
    const widths = computeColWidths(cols)
    const rows = (blk.kids ?? []).filter((kid) => kid.t === 'tr')
    return h.scroll
      .key(key)
      .prop('horizontal', true)
      .prop('testID', 'attndoc-table-scroll')
      .children(
        h.view
          .prop('testID', 'attndoc-table')
          .style({
            borderWidth: 1,
            borderColor: palette.line,
            borderRadius: 6,
            overflow: 'hidden',
          })
          .children(
            ...rows.map((tr, rowIndex) => {
              const isHeader = attrBool(tr, 'header') === true
              const rowCells = (tr.kids ?? []).filter((kid) => kid.t === 'td')
              const cellByCol = new Map<string, Block>()
              for (const td of rowCells) {
                const colId = attrString(td, 'col')
                if (colId && !cellByCol.has(colId)) cellByCol.set(colId, td)
              }
              const orderedCols: ReadonlyArray<{
                readonly spec: TableColSpec
                readonly width: number
                readonly cell: Block | undefined
              }> =
                cols.length > 0
                  ? cols.map((spec, idx) => ({
                      spec,
                      width: widths[idx] ?? minTableColWidth,
                      cell: cellByCol.size > 0 ? cellByCol.get(spec.id) : rowCells[idx],
                    }))
                  : rowCells.map((cell, idx) => ({
                      spec: { id: `c${idx}`, w: 1, align: 'left' as const, bg: null },
                      width: minTableColWidth,
                      cell,
                    }))

              const rowKey = tr.id || `${key}/r${rowIndex}`
              return h.view
                .key(rowKey)
                .prop('testID', isHeader ? 'attndoc-table-header-row' : 'attndoc-table-row')
                .style({
                  flexDirection: 'row',
                  borderTopWidth: rowIndex === 0 ? 0 : 1,
                  borderTopColor: palette.line,
                })
                .children(
                  ...orderedCols.map(({ spec, width, cell }, colIndex) => {
                    const align = asAlign(cell?.attrs?.['align']) ?? spec.align
                    const cellBgToken = (cell ? attrString(cell, 'bg') : null) ?? spec.bg
                    const bg = resolveTintColor(cellBgToken, dark) ?? (isHeader ? palette.sunken : undefined)
                    const cellKey = `${rowKey}/${spec.id}/${colIndex}`
                    return h.view
                      .key(cellKey)
                      .prop('testID', 'attndoc-table-cell')
                      .style({
                        width,
                        padding: 8,
                        gap: 4,
                        borderLeftWidth: colIndex === 0 ? 0 : 1,
                        borderLeftColor: palette.line,
                        ...(bg ? { backgroundColor: bg } : {}),
                      })
                      .children(
                        cell && (cell.c?.length ?? 0) > 0
                          ? h.text
                              .style({
                                ...bodyStyle,
                                fontSize: 13,
                                lineHeight: 18,
                                fontWeight: isHeader ? '600' : '400',
                                textAlign: align,
                              })
                              .children(...renderRuns(cell.c, cellKey, { fontSize: 13, lineHeight: 18 }))
                          : null,
                        ...(cell?.kids ? renderBlocks(cell.kids, cellKey) : []),
                      )
                  }),
                )
            }),
          ),
      )
  }

  const renderListItem = (item: Block, marker: string, key: string): BlockView =>
    h.view
      .key(item.id || key)
      .style({ flexDirection: 'row', gap: 8 })
      .children(
        h.text.style({ ...bodyStyle, color: palette.muted, minWidth: 16 }).children(marker),
        h.view
          .style({ flex: 1, minWidth: 0, gap: 4 })
          .children(
            (item.c?.length ?? 0) > 0 ? h.text.style(bodyStyle).children(...renderRuns(item.c, key)) : null,
            ...(item.kids ? renderBlocks(item.kids, key) : []),
          ),
      )

  const renderBlock = (blk: Block, key: string): BlockView => {
    switch (blk.t) {
      case 'p': {
        const hasText = (blk.c?.length ?? 0) > 0
        const hasKids = (blk.kids?.length ?? 0) > 0
        if (!hasKids) {
          return h.text
            .key(key)
            .style(bodyStyle)
            .children(...renderRuns(blk.c, key))
        }
        return h.view
          .key(key)
          .style({ gap: 6 })
          .children(
            hasText ? h.text.style(bodyStyle).children(...renderRuns(blk.c, key)) : null,
            h.view.style({ paddingLeft: 14, gap: 6 }).children(...renderBlocks(blk.kids!, key)),
          )
      }
      case 'h1':
      case 'h2':
      case 'h3': {
        const fontSize = headingSizes[blk.t] ?? 17
        return h.text
          .key(key)
          .prop('accessibilityRole', 'header')
          .style({ ...bodyStyle, fontSize, lineHeight: undefined, fontWeight: '700' })
          .children(...renderRuns(blk.c, key, { fontSize }))
      }
      case 'ul':
        return h.view
          .key(key)
          .style({ gap: 4 })
          .children(
            ...(blk.kids ?? []).map((kid, idx) =>
              kid.t === 'li' ? renderListItem(kid, '•', `${key}/${idx}`) : renderBlock(kid, `${key}/${idx}`),
            ),
          )
      case 'ol': {
        const start = attrNumber(blk, 'start') ?? 1
        let itemIndex = 0
        return h.view
          .key(key)
          .style({ gap: 4 })
          .children(
            ...(blk.kids ?? []).map((kid, idx) =>
              kid.t === 'li'
                ? renderListItem(kid, `${start + itemIndex++}.`, `${key}/${idx}`)
                : renderBlock(kid, `${key}/${idx}`),
            ),
          )
      }
      case 'li':
        return renderListItem(blk, '•', key)
      case 'todo': {
        const optimistic = context.optimisticTodo(blk.id)
        const checked = optimistic ?? attrBool(blk, 'checked') === true
        const disabled = !context.live || !context.canToggleTodo || context.togglingTodo
        const label = plainTextOfRuns(blk.c).trim() || blk.id
        const row = Pressable(h, {
          onPress: AppMessage.PressedToggleSeedTodo({ blockId: blk.id, checked: !checked }),
          props: { disabled, hitSlop: 8, pressedStyle: { opacity: 0.6 } },
        })
          .prop('testID', 'attndoc-todo')
          .prop('accessibilityRole', 'checkbox')
          .prop('accessibilityLabel', label)
          .prop('accessibilityState', { checked, disabled })
          .style({ flexDirection: 'row', alignItems: 'flex-start', gap: 8 })
          .children(
            h.text
              .style({
                ...bodyStyle,
                color: checked ? palette.accent : palette.muted,
                minWidth: 18,
              })
              .children(checked ? '☑' : '☐'),
            h.text
              .style({
                ...bodyStyle,
                flex: 1,
                ...(checked ? { color: palette.muted, textDecorationLine: 'line-through' } : {}),
              })
              .children(...renderRuns(blk.c, key)),
          )
        if (!blk.kids || blk.kids.length === 0) return row.key(key)
        return h.view
          .key(key)
          .style({ gap: 6 })
          .children(row, h.view.style({ paddingLeft: 24, gap: 6 }).children(...renderBlocks(blk.kids, key)))
      }
      case 'quote':
        return h.view
          .key(key)
          .style({ borderLeftWidth: 3, borderLeftColor: palette.line, paddingLeft: 10, gap: 6 })
          .children(
            (blk.c?.length ?? 0) > 0 ? h.text.style(bodyStyle).children(...renderRuns(blk.c, key)) : null,
            ...(blk.kids ? renderBlocks(blk.kids, key) : []),
          )
      case 'callout': {
        const tone = attrString(blk, 'tone') ?? 'note'
        const styled = calloutStyle(tone, dark, palette)
        return h.view
          .key(key)
          .prop('testID', 'attndoc-callout')
          .style({
            borderLeftWidth: 3,
            borderLeftColor: styled.border,
            backgroundColor: styled.bg,
            borderRadius: 8,
            padding: 12,
            gap: 6,
          })
          .children(
            h.text
              .style({ fontSize: 11, fontWeight: '700', letterSpacing: 0.5, color: styled.border })
              .children(styled.label),
            (blk.c?.length ?? 0) > 0 ? h.text.style(bodyStyle).children(...renderRuns(blk.c, key)) : null,
            ...(blk.kids ? renderBlocks(blk.kids, key) : []),
          )
      }
      case 'toggle': {
        const defaultCollapsed = attrBool(blk, 'collapsed') === true
        const open = context.toggleOpen(blk.id, defaultCollapsed)
        const label = plainTextOfRuns(blk.c).trim() || 'Toggle'
        return h.view
          .key(key)
          .style({ gap: 6 })
          .children(
            Pressable(h, {
              onPress: AppMessage.PressedToggleAttnDocBlock({ blockId: blk.id, defaultCollapsed }),
              props: { hitSlop: 8, pressedStyle: { opacity: 0.6 } },
            })
              .prop('testID', 'attndoc-toggle')
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', label)
              .prop('accessibilityState', { expanded: open })
              .style({ flexDirection: 'row', alignItems: 'flex-start', gap: 8 })
              .children(
                h.text.style({ ...bodyStyle, color: palette.muted, minWidth: 16 }).children(open ? '▾' : '▸'),
                h.text
                  .style({ ...bodyStyle, flex: 1, fontWeight: '600' })
                  .children(...renderRuns(blk.c, key)),
              ),
            open && blk.kids && blk.kids.length > 0
              ? h.view
                  .prop('testID', 'attndoc-toggle-body')
                  .style({ paddingLeft: 20, gap: 6 })
                  .children(...renderBlocks(blk.kids, key))
              : null,
          )
      }
      case 'columns':
        return h.view
          .key(key)
          .prop('testID', 'attndoc-columns')
          .style({ flexDirection: 'column', gap: 10 })
          .children(...(blk.kids ?? []).map((kid, idx) => renderBlock(kid, `${key}/${idx}`)))
      case 'col':
        return h.view
          .key(key)
          .prop('testID', 'attndoc-col')
          .style({ gap: 8 })
          .children(...(blk.kids ? renderBlocks(blk.kids, key) : []))
      case 'table':
        return renderTable(blk, key)
      case 'code':
        return renderCodeBox(key, plainTextOfRuns(blk.c), attrString(blk, 'lang'))
      case 'mermaid':
        return renderDiagram(key, plainTextOfRuns(blk.c))
      case 'divider':
        return h.view.key(key).style({ height: 1, backgroundColor: palette.line })
      case 'image': {
        const alt = attrString(blk, 'alt') ?? ''
        const caption = attrString(blk, 'caption') ?? ''
        const src = attrString(blk, 'src') ?? ''
        const label = alt || caption || src || 'Image'
        return h.view
          .key(key)
          .prop('testID', 'attndoc-image')
          .style({
            backgroundColor: palette.sunken,
            borderRadius: 8,
            padding: 10,
            gap: 4,
          })
          .children(
            h.text
              .prop('accessibilityRole', 'link')
              .prop('accessibilityLabel', label)
              .style({ fontSize: 15, color: palette.accent, textDecorationLine: 'underline' })
              .on('press', () => context.press(src))
              .children(label),
            caption && caption !== label
              ? h.text.style({ fontSize: 12, color: palette.muted }).children(caption)
              : null,
          )
      }
      case 'raw_md':
        return h.view
          .key(key)
          .prop('testID', 'attndoc-raw-md')
          .style({
            backgroundColor: palette.sunken,
            borderRadius: 8,
            padding: 10,
            gap: 4,
          })
          .children(
            h.text.style({ ...monospace, fontSize: 11, color: palette.muted }).children('Raw markdown'),
            h.text
              .prop('selectable', true)
              .style({ ...monospace, fontSize: 13, color: palette.text })
              .children(plainTextOfRuns(blk.c)),
          )
      default: {
        const hasText = (blk.c?.length ?? 0) > 0
        const hasKids = (blk.kids?.length ?? 0) > 0
        return h.view
          .key(key)
          .prop('testID', 'attndoc-unknown-block')
          .style({
            backgroundColor: palette.sunken,
            borderWidth: 1,
            borderColor: palette.line,
            borderRadius: 8,
            padding: 10,
            gap: 6,
          })
          .children(
            h.text
              .style({ ...monospace, fontSize: 12, color: palette.muted })
              .children(`Unsupported block (${blk.t})`),
            hasText ? h.text.style(bodyStyle).children(...renderRuns(blk.c, key)) : null,
            hasKids ? h.view.style({ gap: 6 }).children(...renderBlocks(blk.kids!, key)) : null,
          )
      }
    }
  }

  const renderBlocks = (blocks: ReadonlyArray<Block>, prefix: string): ReadonlyArray<BlockView> =>
    blocks.map((blk, idx) => renderBlock(blk, blk.id || `${prefix}/${idx}`))

  return h.view
    .prop('testID', 'attndoc-body')
    .style({ gap: 10 })
    .children(...renderBlocks(parsed.doc.blocks, 'a1'))
}
