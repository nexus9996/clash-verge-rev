import { tags } from '@lezer/highlight'
import type { Tag } from '@lezer/highlight'

/**
 * Syntax palettes for the configuration editor. These are VS Code's default
 * dark and light token colors, which the editor inherited from Monaco: they
 * read as familiar to anyone who has edited YAML before, which a palette
 * derived from the app accents would not.
 */
export interface SyntaxColorRule {
  tags: Tag[]
  color: string
  italic?: boolean
  bold?: boolean
  underline?: boolean
}

const rule = (
  tags: Tag[],
  color: string,
  style: Pick<SyntaxColorRule, 'italic' | 'bold' | 'underline'> = {},
): SyntaxColorRule => ({ tags, color, ...style })

const keywordTags = [tags.keyword, tags.operatorKeyword, tags.modifier]
const flowTags = [tags.controlKeyword, tags.moduleKeyword]
const nameTags = [tags.name, tags.deleted, tags.character, tags.propertyName]
const attributeTags = [tags.attributeName, tags.labelName]
const stringTags = [tags.string, tags.special(tags.string)]
const literalTags = [tags.number, tags.bool, tags.null]
const commentTags = [tags.comment, tags.lineComment, tags.blockComment]
const typeTags = [tags.typeName, tags.className, tags.namespace]
const variableTags = [tags.variableName, tags.definition(tags.variableName)]
const constantTags = [
  tags.constant(tags.variableName),
  tags.standard(tags.name),
]
const whitespaceTags = [
  tags.operator,
  tags.punctuation,
  tags.separator,
  tags.bracket,
]
const metaTags = [tags.meta, tags.documentMeta, tags.annotation]
const escapeTags = [tags.escape, tags.regexp]
const linkTags = [tags.link, tags.url]

const SYNTAX_COLORS = {
  dark: {
    keyword: '#569CD6',
    flow: '#C586C0',
    name: '#9CDCFE',
    attribute: '#9CDCFE',
    string: '#CE9178',
    literal: '#B5CEA8',
    comment: '#608B4E',
    type: '#3DC9B0',
    tag: '#569CD6',
    variable: '#9CDCFE',
    constant: '#569CD6',
    whitespace: '#D4D4D4',
    meta: '#DCDCAA',
    escape: '#D16969',
    invalid: '#F44747',
    link: '#4A9EEA',
  },
  light: {
    keyword: '#0000FF',
    flow: '#AF00DB',
    name: '#001188',
    attribute: '#FF0000',
    string: '#A31515',
    literal: '#098658',
    comment: '#008000',
    type: '#008080',
    tag: '#800000',
    variable: '#001188',
    constant: '#001188',
    whitespace: '#000000',
    meta: '#808080',
    escape: '#800000',
    invalid: '#CD3131',
    link: '#0451A5',
  },
} as const

export const SYNTAX_RULES_DARK: SyntaxColorRule[] = [
  rule(keywordTags, SYNTAX_COLORS.dark.keyword),
  rule(flowTags, SYNTAX_COLORS.dark.flow),
  rule(nameTags, SYNTAX_COLORS.dark.name),
  rule(attributeTags, SYNTAX_COLORS.dark.attribute),
  rule(stringTags, SYNTAX_COLORS.dark.string),
  rule(literalTags, SYNTAX_COLORS.dark.literal),
  rule(commentTags, SYNTAX_COLORS.dark.comment, { italic: true }),
  rule(typeTags, SYNTAX_COLORS.dark.type),
  rule([tags.tagName], SYNTAX_COLORS.dark.tag),
  rule(variableTags, SYNTAX_COLORS.dark.variable),
  rule(constantTags, SYNTAX_COLORS.dark.constant),
  rule(whitespaceTags, SYNTAX_COLORS.dark.whitespace),
  rule(metaTags, SYNTAX_COLORS.dark.meta),
  rule(escapeTags, SYNTAX_COLORS.dark.escape),
  rule([tags.invalid], SYNTAX_COLORS.dark.invalid),
  rule([tags.emphasis], '', { italic: true }),
  rule([tags.strong], '', { bold: true }),
  rule([tags.heading], SYNTAX_COLORS.dark.keyword, { bold: true }),
  rule(linkTags, SYNTAX_COLORS.dark.link, { underline: true }),
]

export const SYNTAX_RULES_LIGHT: SyntaxColorRule[] = [
  rule(keywordTags, SYNTAX_COLORS.light.keyword),
  rule(flowTags, SYNTAX_COLORS.light.flow),
  rule(nameTags, SYNTAX_COLORS.light.name),
  rule(attributeTags, SYNTAX_COLORS.light.attribute),
  rule(stringTags, SYNTAX_COLORS.light.string),
  rule(literalTags, SYNTAX_COLORS.light.literal),
  rule(commentTags, SYNTAX_COLORS.light.comment, { italic: true }),
  rule(typeTags, SYNTAX_COLORS.light.type),
  rule([tags.tagName], SYNTAX_COLORS.light.tag),
  rule(variableTags, SYNTAX_COLORS.light.variable),
  rule(constantTags, SYNTAX_COLORS.light.constant),
  rule(whitespaceTags, SYNTAX_COLORS.light.whitespace),
  rule(metaTags, SYNTAX_COLORS.light.meta),
  rule(escapeTags, SYNTAX_COLORS.light.escape),
  rule([tags.invalid], SYNTAX_COLORS.light.invalid),
  rule([tags.emphasis], '', { italic: true }),
  rule([tags.strong], '', { bold: true }),
  rule([tags.heading], SYNTAX_COLORS.light.keyword, { bold: true }),
  rule(linkTags, SYNTAX_COLORS.light.link, { underline: true }),
]
