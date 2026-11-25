import {
  autocompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
} from '@codemirror/autocomplete'
import type { EditorState } from '@codemirror/state'

/**
 * Top-level keys of a mihomo/clash configuration, with the shape each one
 * takes. Completion is keyed off the document path, so a proxy entry and the
 * document root offer different sets.
 */
const DOCUMENT_KEYS = [
  'port',
  'socks-port',
  'mixed-port',
  'redir-port',
  'tproxy-port',
  'allow-lan',
  'bind-address',
  'mode',
  'log-level',
  'ipv6',
  'external-controller',
  'external-ui',
  'secret',
  'dns',
  'hosts',
  'proxies',
  'proxy-groups',
  'proxy-providers',
  'rule-providers',
  'rules',
  'sub-rules',
  'tun',
  'sniffer',
  'profile',
  'geodata-mode',
  'geodata-loader',
  'geo-auto-update',
  'geo-update-interval',
  'listeners',
] as const

const PROXY_TYPES = [
  'ss',
  'ssr',
  'vmess',
  'vless',
  'trojan',
  'hysteria',
  'hysteria2',
  'tuic',
  'sshd',
  'socks5',
  'http',
  'anytls',
  'mieru',
  'masque',
  'wireguard',
  'direct',
  'dns',
] as const

const PROXY_GROUP_TYPES = [
  'select',
  'url-test',
  'fallback',
  'load-balance',
  'relay',
] as const

const RULE_TYPES = [
  'DOMAIN',
  'DOMAIN-SUFFIX',
  'DOMAIN-KEYWORD',
  'DOMAIN-REGEX',
  'GEOSITE',
  'GEOIP',
  'SRC-GEOIP',
  'IP-ASN',
  'SRC-IP-ASN',
  'IP-CIDR',
  'IP-CIDR6',
  'SRC-IP-CIDR',
  'IP-SUFFIX',
  'SRC-IP-SUFFIX',
  'SRC-PORT',
  'DST-PORT',
  'IN-PORT',
  'DSCP',
  'PROCESS-NAME',
  'PROCESS-PATH',
  'PROCESS-NAME-REGEX',
  'PROCESS-PATH-REGEX',
  'NETWORK',
  'UID',
  'IN-TYPE',
  'IN-USER',
  'IN-NAME',
  'SUB-RULE',
  'RULE-SET',
  'AND',
  'OR',
  'NOT',
  'MATCH',
] as const

const BUILTIN_POLICIES = ['DIRECT', 'REJECT', 'REJECT-DROP', 'PASS'] as const

const PROXY_COMMON_KEYS = [
  'name',
  'type',
  'server',
  'port',
  'username',
  'password',
  'cipher',
  'uuid',
  'alterId',
  'network',
  'tls',
  'udp',
  'sni',
  'servername',
  'alpn',
  'skip-cert-verify',
  'fingerprint',
  'ws-opts',
  'grpc-opts',
  'reality-opts',
  'flow',
  'client-fingerprint',
  'tfo',
  'mptcp',
  'interface-name',
  'routing-mark',
  'ip-version',
  'dialer-proxy',
] as const

const GROUP_KEYS = [
  'name',
  'type',
  'proxies',
  'use',
  'url',
  'interval',
  'lazy',
  'timeout',
  'tolerance',
  'strategy',
  'disable-udp',
  'filter',
  'include-all',
  'include-all-proxies',
  'include-all-providers',
] as const

type Section = 'proxies' | 'proxy-groups' | 'rules' | 'root' | 'other'

const SECTION_BY_KEY: Record<string, Section> = {
  proxies: 'proxies',
  'proxy-groups': 'proxy-groups',
  rules: 'rules',
}

const completions = (labels: readonly string[]): Completion[] =>
  labels.map((label) => ({ label, type: 'property' }))

/**
 * Reads the key path that contains `pos` by walking parent mapping pairs. A
 * top-level `- name: x` item inside `proxies` is one mapping level deeper than
 * the section key itself.
 */
/**
 * Finds which section encloses the cursor. Read from the document text rather
 * than the syntax tree: a line that ends in an empty value (`type: `) leaves
 * Lezer in error recovery with no structure above the cursor, which is exactly
 * the moment completion is most useful.
 */
const resolveSection = (state: EditorState, pos: number): Section => {
  const cursorLine = state.doc.lineAt(pos).number

  // Walk upwards for the nearest line that is not indented: that is the
  // section key the cursor sits under.
  for (let number = cursorLine; number >= 1; number--) {
    const text = state.doc.line(number).text
    if (text.trim() === '' || text.trimStart().startsWith('#')) continue
    if (/^\s/.test(text) || text.trimStart().startsWith('-')) continue

    // A line still being typed (`po`) has no colon yet: the cursor is at the
    // root, not inside a section.
    const key = /^([A-Za-z0-9_-]+)\s*:/.exec(text)?.[1]
    if (key === undefined) return 'root'
    return SECTION_BY_KEY[key] ?? 'other'
  }
  return 'root'
}

const identifierBefore = (state: EditorState, pos: number) => {
  const line = state.doc.lineAt(pos)
  const before = line.text.slice(0, pos - line.from)
  const match = /([A-Za-z0-9_.-]+)$/.exec(before)
  return match
    ? { from: pos - match[1].length, text: match[1] }
    : { from: pos, text: '' }
}

/**
 * Schema-aware completion for mihomo configuration files. This replaces the
 * JSON-Schema service Monaco used to run for YAML: the same key and enum
 * knowledge, resolved structurally from the document instead of from a
 * downloaded schema.
 */
export const yamlCompletionsFor = (
  context: CompletionContext,
): CompletionResult | null => {
  const { state, pos } = context
  const line = state.doc.lineAt(pos).text
  const column = pos - state.doc.lineAt(pos).from

  // A rule entry is a single flow scalar: `DOMAIN-SUFFIX,example.com,DIRECT`.
  const ruleScope = resolveSection(state, pos)
  if (ruleScope === 'rules' && !line.trimStart().startsWith('- name:')) {
    const segmentStart = line.lastIndexOf(',', column - 1) + 1
    const typed = line.slice(segmentStart, column).trimStart()
    const isFirstSegment =
      line.indexOf(',') === -1 || line.lastIndexOf(',', column - 1) === -1
    if (isFirstSegment) {
      return {
        from: segmentStart,
        options: RULE_TYPES.map((label) => ({ label, type: 'keyword' })),
        validFor: /^[A-Z-]*$/,
      }
    }
    if (context.explicit || typed.length > 0) {
      return {
        from: segmentStart,
        options: BUILTIN_POLICIES.map((label) => ({ label, type: 'constant' })),
        validFor: /^[A-Z-]*$/,
      }
    }
    return null
  }

  const valueMatch = /^\s*(?:-\s+)?([A-Za-z0-9_-]+)\s*:(.*)$/.exec(line)
  if (valueMatch && column > line.indexOf(':')) {
    const [, key, rest] = valueMatch
    const valueFrom =
      state.doc.lineAt(pos).from +
      line.indexOf(':') +
      1 +
      (rest.length - rest.trimStart().length)

    if (key === 'type' && ruleScope === 'proxies') {
      return {
        from: valueFrom,
        options: PROXY_TYPES.map((label) => ({ label, type: 'enum' })),
        validFor: /^[a-z0-9-]*$/,
      }
    }
    if (key === 'type' && ruleScope === 'proxy-groups') {
      return {
        from: valueFrom,
        options: PROXY_GROUP_TYPES.map((label) => ({ label, type: 'enum' })),
        validFor: /^[a-z-]*$/,
      }
    }
    return null
  }

  const identifier = identifierBefore(state, pos)
  const scope = ruleScope

  if (scope === 'proxies') {
    return {
      from: identifier.from,
      options: [
        ...completions(PROXY_COMMON_KEYS),
        ...(context.explicit ? completions(['name', 'type']) : []),
      ],
      validFor: /^[A-Za-z0-9_-]*$/,
    }
  }
  if (scope === 'proxy-groups') {
    return {
      from: identifier.from,
      options: completions(GROUP_KEYS),
      validFor: /^[A-Za-z0-9_-]*$/,
    }
  }
  if (scope === 'rules' || scope === 'other') return null

  return {
    from: identifier.from,
    options: completions(DOCUMENT_KEYS),
    validFor: /^[A-Za-z0-9_-]*$/,
  }
}

export const yamlCompletion = autocompletion({
  override: [yamlCompletionsFor],
  activateOnTyping: true,
  defaultKeymap: false,
})
