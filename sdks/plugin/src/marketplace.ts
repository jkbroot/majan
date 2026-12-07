/**
 * Marketplace index tools: an Ed25519 signing key, a plugin index pinned by
 * sha256, and its detached signature.
 *
 * The server verifies the signature over the exact bytes of the index file,
 * with the public key given as base64 of the raw 32 bytes. These functions
 * therefore always sign and verify the bytes as read from disk, never a
 * re-serialized copy, and write the index in one stable form (2-space JSON
 * with a trailing newline) so the same content always gives the same bytes.
 *
 * node:crypto only: Ed25519 is built into Node.
 */
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify, type KeyObject } from 'node:crypto'

import { PluginError } from './index.js'

export const INDEX_FORMAT = 1
export const MAX_INDEX_BYTES = 2 * 1024 * 1024
export const MAX_ARTIFACT_BYTES = 8 * 1024 * 1024
export const MAX_PLUGINS = 500
export const MAX_VERSIONS = 50
export const MAX_LOCALES = 20
export const MAX_NAME_CHARS = 80
export const MAX_DESCRIPTION_CHARS = 500
export const MAX_AUTHOR_CHARS = 80
export const MAX_LICENSE_CHARS = 80
export const MAX_TAGS = 10
export const MAX_TAG_CHARS = 30
export const MAX_INDEX_NAME_CHARS = 120
export const MAX_URL_CHARS = 2048

/**
 * An Ed25519 public key in SPKI DER is always 44 bytes: this fixed 12-byte
 * header (SEQUENCE, AlgorithmIdentifier with OID 1.3.101.112, BIT STRING of
 * 33 bytes with 0 unused bits) followed by the raw 32-byte key.
 */
export const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex')

export type LocaleMap = Record<string, string>

export interface IndexVersion {
  version: string
  url: string
  sha256: string
  size: number
  published_at?: string
  [key: string]: unknown
}

export interface IndexPlugin {
  id: string
  name: LocaleMap
  description: LocaleMap
  author?: string
  homepage?: string
  license?: string
  tags?: string[]
  versions: IndexVersion[]
  [key: string]: unknown
}

export interface MarketIndex {
  format: number
  name: string
  updated_at?: string
  plugins: IndexPlugin[]
  [key: string]: unknown
}

/** Plugin-level fields `index add` takes from a meta file, over the manifest's own. */
export interface PluginMeta {
  name?: LocaleMap
  description?: LocaleMap
  author?: string
  homepage?: string
  license?: string
  tags?: string[]
}

export interface IndexCheckOptions {
  /** Accept http artifact URLs and homepages (local tests only, like MAJAN_MARKETPLACE_ALLOW_PRIVATE). */
  allowHttp?: boolean
}

// Same rule as a plugin id: lower_snake_case, starts with a letter, at most
// 63 characters, never in the reserved majan_ namespace.
const ID_RE = /^[a-z][a-z0-9_]{0,62}$/
const VERSION_RE = /^(\d{1,6})\.(\d{1,6})\.(\d{1,6})$/
const SHA256_RE = /^[0-9a-f]{64}$/
const TAG_RE = /^[a-z0-9-]+$/
const LOCALE_RE = /^[A-Za-z0-9-]{1,10}$/
const BASE64_RE = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/
const TIMESTAMP_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/

const META_KEYS = ['name', 'description', 'author', 'homepage', 'license', 'tags']

const fail = (m: string) => new PluginError(m)
const chars = (s: string) => [...s].length
const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** True for a plugin id the server accepts. */
export function validPluginId(id: unknown): id is string {
  return typeof id === 'string' && ID_RE.test(id) && !id.startsWith('majan_')
}

/** True for `MAJOR.MINOR.PATCH` with 1 to 6 digits per part, as the server's `valid_version`. */
export function validVersion(v: unknown): v is string {
  return typeof v === 'string' && VERSION_RE.test(v)
}

/** Compares two versions numerically, part by part: negative, zero or positive. */
export function compareVersions(a: string, b: string): number {
  const pa = a.split('.').map(Number)
  const pb = b.split('.').map(Number)
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0)
    if (d !== 0) return d
  }
  return 0
}

/** The highest version of a plugin entry ("latest"), or null when it has none. */
export function latestVersion(plugin: Pick<IndexPlugin, 'versions'>): string | null {
  let best: string | null = null
  for (const v of plugin.versions) if (best === null || compareVersions(v.version, best) > 0) best = v.version
  return best
}

/** The current time as `2026-12-07T10:00:00Z` (whole seconds, UTC). */
export function timestamp(now: Date = new Date()): string {
  return now.toISOString().replace(/\.\d{3}Z$/, 'Z')
}

/**
 * A fresh `updated_at`: the current time, but always at least one second
 * after `previous`. The server refuses an index older than the newest it has
 * accepted (`index_stale`), which stops a replay of an older signed index, so
 * every publish must move this forward even if the clock lags.
 */
export function nextTimestamp(previous: unknown, now: Date = new Date()): string {
  let t = Math.floor(now.getTime() / 1000) * 1000
  const prev = typeof previous === 'string' ? Date.parse(previous) : NaN
  if (!Number.isNaN(prev) && t <= prev) t = (Math.floor(prev / 1000) + 1) * 1000
  return timestamp(new Date(t))
}

/** A copy of the index with `updated_at` moved forward (see `nextTimestamp`). */
export function touchIndex(index: MarketIndex, now: Date = new Date()): MarketIndex {
  return { ...index, updated_at: nextTimestamp(index.updated_at, now) }
}

function checkUrl(where: string, value: unknown, allowHttp: boolean): void {
  if (typeof value !== 'string') throw fail(`${where} must be a URL`)
  if (value.length > MAX_URL_CHARS) throw fail(`${where} may be at most ${MAX_URL_CHARS} characters`)
  let u: URL
  try {
    u = new URL(value)
  } catch {
    throw fail(`${where} is not a valid URL`)
  }
  if (u.protocol !== 'https:' && !(u.protocol === 'http:' && allowHttp)) throw fail(`${where} must be https`)
  if (!u.hostname) throw fail(`${where} needs a host`)
  if (u.username || u.password) throw fail(`${where} may not carry a user name or password`)
}

function checkLocales(where: string, value: unknown, max: number): void {
  if (!isObject(value)) throw fail(`${where} must be an object of locale to text`)
  const entries = Object.entries(value)
  if (entries.length > MAX_LOCALES) throw fail(`${where} may have at most ${MAX_LOCALES} locales`)
  for (const [locale, text] of entries) {
    if (!LOCALE_RE.test(locale)) throw fail(`${where} has an invalid locale \`${locale}\` (1 to 10 of A-Z, a-z, 0-9 and -)`)
    if (typeof text !== 'string') throw fail(`${where}.${locale} must be text`)
    if (chars(text) > max) throw fail(`${where}.${locale} may be at most ${max} characters`)
  }
}

function checkText(where: string, value: unknown, max: number): void {
  if (value === undefined) return
  if (typeof value !== 'string') throw fail(`${where} must be text`)
  if (chars(value) > max) throw fail(`${where} may be at most ${max} characters`)
}

// Optional for the server; when present it must be a full timestamp.
function checkTimestamp(where: string, value: unknown): void {
  if (value === undefined) return
  if (typeof value !== 'string' || !TIMESTAMP_RE.test(value) || Number.isNaN(Date.parse(value))) {
    throw fail(`${where} must be a timestamp like 2026-12-07T10:00:00Z`)
  }
}

function checkVersion(where: string, v: unknown, allowHttp: boolean): void {
  if (!isObject(v)) throw fail(`${where} must be an object`)
  if (!validVersion(v.version)) throw fail(`${where}.version must look like 1.2.3`)
  checkUrl(`${where}.url`, v.url, allowHttp)
  if (typeof v.sha256 !== 'string' || !SHA256_RE.test(v.sha256)) throw fail(`${where}.sha256 must be 64 lowercase hex characters`)
  if (typeof v.size !== 'number' || !Number.isInteger(v.size) || v.size < 1 || v.size > MAX_ARTIFACT_BYTES) {
    throw fail(`${where}.size must be a whole number of bytes from 1 to ${MAX_ARTIFACT_BYTES}`)
  }
  checkTimestamp(`${where}.published_at`, v.published_at)
}

function checkPlugin(where: string, p: unknown, allowHttp: boolean): void {
  if (!isObject(p)) throw fail(`${where} must be an object`)
  if (!validPluginId(p.id)) throw fail(`${where}.id must be lower_snake_case, up to 63 characters, and not start with majan_`)
  where = `plugin ${p.id}`
  checkLocales(`${where}: name`, p.name, MAX_NAME_CHARS)
  checkLocales(`${where}: description`, p.description, MAX_DESCRIPTION_CHARS)
  checkText(`${where}: author`, p.author, MAX_AUTHOR_CHARS)
  checkText(`${where}: license`, p.license, MAX_LICENSE_CHARS)
  if (p.homepage !== undefined) checkUrl(`${where}: homepage`, p.homepage, false)
  if (p.tags !== undefined) {
    if (!Array.isArray(p.tags)) throw fail(`${where}: tags must be a list`)
    if (p.tags.length > MAX_TAGS) throw fail(`${where}: at most ${MAX_TAGS} tags`)
    for (const t of p.tags) {
      if (typeof t !== 'string' || !TAG_RE.test(t) || t.length > MAX_TAG_CHARS) {
        throw fail(`${where}: tag ${JSON.stringify(t)} must be 1 to ${MAX_TAG_CHARS} characters of a-z, 0-9 and -`)
      }
    }
  }
  if (!Array.isArray(p.versions) || p.versions.length === 0) throw fail(`${where}: versions must be a non-empty list`)
  if (p.versions.length > MAX_VERSIONS) throw fail(`${where}: at most ${MAX_VERSIONS} versions`)
  const seen = new Set<string>()
  p.versions.forEach((v, i) => {
    checkVersion(`${where}: versions[${i}]`, v, allowHttp)
    // Numeric identity, as the server compares: 1.0.0 and 01.0.0 are the same version.
    const version = (v as IndexVersion).version
    const key = version.split('.').map(Number).join('.')
    if (seen.has(key)) throw fail(`${where}: version ${version} is listed twice`)
    seen.add(key)
  })
}

/**
 * Checks a parsed index against every limit of the marketplace contract.
 * Unknown keys are allowed (the server ignores them). Throws a PluginError
 * naming the first problem.
 */
export function checkIndex(index: unknown, options: IndexCheckOptions = {}): asserts index is MarketIndex {
  const allowHttp = options.allowHttp ?? false
  if (!isObject(index)) throw fail('the index must be a JSON object')
  if (index.format !== INDEX_FORMAT) throw fail(`index format must be ${INDEX_FORMAT}`)
  if (typeof index.name !== 'string') throw fail('index name must be text')
  if (chars(index.name) > MAX_INDEX_NAME_CHARS) throw fail(`index name may be at most ${MAX_INDEX_NAME_CHARS} characters`)
  checkTimestamp('index updated_at', index.updated_at)
  if (!Array.isArray(index.plugins)) throw fail('index plugins must be a list')
  if (index.plugins.length > MAX_PLUGINS) throw fail(`an index may list at most ${MAX_PLUGINS} plugins`)
  const ids = new Set<string>()
  index.plugins.forEach((p, i) => {
    checkPlugin(`plugins[${i}]`, p, allowHttp)
    const id = (p as IndexPlugin).id
    if (ids.has(id)) throw fail(`plugin ${id} is listed twice`)
    ids.add(id)
  })
}

/** The stable form of an index: 2-space JSON with a trailing newline. */
export function serializeIndex(index: MarketIndex): Buffer {
  return Buffer.from(JSON.stringify(index, null, 2) + '\n', 'utf8')
}

/** Checks an index and returns its stable bytes, refusing more than 2 MiB. */
export function encodeIndex(index: MarketIndex, options: IndexCheckOptions = {}): Buffer {
  checkIndex(index, options)
  const bytes = serializeIndex(index)
  if (bytes.length > MAX_INDEX_BYTES) throw fail(`the index is ${bytes.length} bytes; the limit is ${MAX_INDEX_BYTES}`)
  return bytes
}

/** Parses and checks index bytes as read from disk or the network. */
export function parseIndex(bytes: Uint8Array, options: IndexCheckOptions = {}): MarketIndex {
  if (bytes.length > MAX_INDEX_BYTES) throw fail(`the index is ${bytes.length} bytes; the limit is ${MAX_INDEX_BYTES}`)
  let parsed: unknown
  try {
    parsed = JSON.parse(Buffer.from(bytes).toString('utf8'))
  } catch (e) {
    throw fail(`the index is not valid JSON: ${(e as Error).message}`)
  }
  checkIndex(parsed, options)
  return parsed
}

/** A new, empty index. */
export function emptyIndex(name = 'Majan plugins', now: Date = new Date()): MarketIndex {
  return { format: INDEX_FORMAT, name, updated_at: timestamp(now), plugins: [] }
}

export interface AddOptions {
  /** Where the artifact (the exact bytes of plugin.json) will be served. */
  url: string
  meta?: PluginMeta
  now?: Date
  allowHttp?: boolean
}

export interface AddResult {
  index: MarketIndex
  /** False when the same version with the same sha256 was already listed and nothing else changed. */
  changed: boolean
  id: string
  version: string
  sha256: string
  size: number
}

/**
 * Inserts or updates a plugin version from the exact bytes of its manifest.
 * Refuses a version already listed with a different sha256. Adding the same
 * bytes again changes nothing (not even `updated_at`), so an existing
 * signature stays valid. The input index is not modified.
 */
export function addToIndex(current: MarketIndex, artifact: Uint8Array, options: AddOptions): AddResult {
  const allowHttp = options.allowHttp ?? false
  const now = options.now ?? new Date()
  if (artifact.length === 0 || artifact.length > MAX_ARTIFACT_BYTES) {
    throw fail(`the plugin file must be 1 to ${MAX_ARTIFACT_BYTES} bytes`)
  }
  let manifest: Record<string, unknown>
  try {
    const parsed: unknown = JSON.parse(Buffer.from(artifact).toString('utf8'))
    if (!isObject(parsed)) throw new Error('not an object')
    manifest = parsed
  } catch (e) {
    throw fail(`the plugin file is not a JSON manifest: ${(e as Error).message}`)
  }
  if (manifest.format !== 1) throw fail('the plugin file is not a format 1 manifest (run majan-plugin build)')
  if (!validPluginId(manifest.id)) throw fail('the manifest id must be lower_snake_case, up to 63 characters, and not start with majan_')
  if (!validVersion(manifest.version)) throw fail('the manifest version must look like 1.2.3')
  checkUrl('--url', options.url, allowHttp)
  const id = manifest.id
  const version = manifest.version
  const sha256 = createHash('sha256').update(artifact).digest('hex')
  const size = artifact.length

  const index = structuredClone(current)
  const existing = index.plugins.find((p) => p.id === id)
  const meta = options.meta ?? {}
  if (!isObject(meta)) throw fail('the meta file must be a JSON object')
  for (const k of Object.keys(meta)) {
    if (!META_KEYS.includes(k)) throw fail(`the meta file has an unknown key \`${k}\` (allowed: ${META_KEYS.join(', ')})`)
  }
  const fromManifest: PluginMeta = {}
  if (isObject(manifest.name)) fromManifest.name = manifest.name as LocaleMap
  if (isObject(manifest.description)) fromManifest.description = manifest.description as LocaleMap

  const plugin: IndexPlugin = existing ?? { id, name: {}, description: {}, versions: [] }
  // The manifest's name and description describe the plugin only from its
  // newest version: re-adding an older file must not roll them back.
  const latest = existing ? latestVersion(existing) : null
  const newest = latest === null || compareVersions(version, latest) >= 0
  for (const [k, v] of Object.entries({ ...(newest ? fromManifest : {}), ...meta })) {
    if (v !== undefined) (plugin as Record<string, unknown>)[k] = v
  }
  const listed = plugin.versions.find((v) => v.version === version)
  if (listed && listed.sha256 !== sha256) {
    throw fail(`${id} ${version} is already listed with sha256 ${listed.sha256}; publish a new version instead`)
  }
  if (listed) {
    listed.url = options.url
    listed.size = size
  } else {
    plugin.versions.push({ version, url: options.url, sha256, size, published_at: timestamp(now) })
  }
  plugin.versions.sort((a, b) => compareVersions(b.version, a.version))
  // A new entry gets its keys in reading order, versions last; existing
  // entries keep the order they already have.
  if (!existing) {
    const { versions, ...rest } = plugin
    index.plugins.push({ ...rest, versions } as IndexPlugin)
  }
  index.plugins.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))

  const changed = !serializeIndex(index).equals(serializeIndex(current))
  if (changed) index.updated_at = nextTimestamp(current.updated_at, now)
  checkIndex(index, { allowHttp })
  return { index, changed, id, version, sha256, size }
}

// Keys

export interface KeyPair {
  /** PKCS#8 PEM. Keep it secret: write it with mode 0600 and never print it. */
  privateKeyPem: string
  /** base64 of the raw 32-byte public key, the form MAJAN_MARKETPLACE_KEY takes. */
  publicKey: string
}

/** The raw 32-byte Ed25519 public key: the SPKI DER minus its fixed 12-byte header. */
export function rawPublicKey(key: KeyObject): Buffer {
  const pub = key.type === 'private' ? createPublicKey(key) : key
  if (pub.asymmetricKeyType !== 'ed25519') throw fail('the key is not an Ed25519 key')
  const der = pub.export({ format: 'der', type: 'spki' })
  if (der.length !== 44 || !der.subarray(0, 12).equals(ED25519_SPKI_PREFIX)) throw fail('unexpected Ed25519 public key encoding')
  return der.subarray(12)
}

/** A public key object from base64 of the raw 32 bytes (strict, padded base64). */
export function publicKeyFromBase64(b64: string): KeyObject {
  const raw = decodeBase64('public key', b64, 32)
  return createPublicKey({ key: Buffer.concat([ED25519_SPKI_PREFIX, raw]), format: 'der', type: 'spki' })
}

/** Decodes standard, padded base64 of an exact length, after trimming surrounding whitespace. */
export function decodeBase64(what: string, text: string, length: number): Buffer {
  const t = text.trim()
  if (!BASE64_RE.test(t)) throw fail(`the ${what} is not standard base64`)
  const bytes = Buffer.from(t, 'base64')
  if (bytes.length !== length) throw fail(`the ${what} must be ${length} bytes, got ${bytes.length}`)
  return bytes
}

/** A new Ed25519 key pair. */
export function generateKeys(): KeyPair {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  return {
    privateKeyPem: privateKey.export({ format: 'pem', type: 'pkcs8' }).toString(),
    publicKey: rawPublicKey(publicKey).toString('base64'),
  }
}

/** Loads a PKCS#8 PEM Ed25519 private key. */
export function loadPrivateKey(pem: string | Buffer): KeyObject {
  let key: KeyObject
  try {
    key = createPrivateKey({ key: pem, format: 'pem' })
  } catch {
    throw fail('the key file is not a PEM private key')
  }
  if (key.asymmetricKeyType !== 'ed25519') throw fail('the key file is not an Ed25519 key')
  return key
}

/** Signs exact bytes: base64 of the raw 64-byte Ed25519 signature. */
export function signBytes(bytes: Uint8Array, key: KeyObject): string {
  if (key.asymmetricKeyType !== 'ed25519' || key.type !== 'private') throw fail('signing needs an Ed25519 private key')
  return sign(null, bytes, key).toString('base64')
}

/** Verifies a base64 signature over exact bytes with a base64 raw public key. */
export function verifyBytes(bytes: Uint8Array, signature: string, publicKey: string): boolean {
  const sig = decodeBase64('signature', signature, 64)
  return verify(null, bytes, publicKeyFromBase64(publicKey), sig)
}
