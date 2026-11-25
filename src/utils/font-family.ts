import getSystem from './get-system'

const OS = getSystem()

const EDITOR_FONT_FAMILY_BASE = [
  'Fira Code',
  'JetBrains Mono',
  'Roboto Mono',
  '"Source Code Pro"',
  'Consolas',
  'Menlo',
  'Monaco',
  'monospace',
  '"Courier New"',
  '"Apple Color Emoji"',
]

if (OS === 'windows') {
  EDITOR_FONT_FAMILY_BASE.push('twemoji mozilla')
}

export const EDITOR_FONT_FAMILY = EDITOR_FONT_FAMILY_BASE.join(', ')
