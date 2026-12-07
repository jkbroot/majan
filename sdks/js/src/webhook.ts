// Checks requests signed by a Majan flow (`request` step with `sign`, or a
// webhook made in the panel). The signature is the hex HMAC-SHA256 of
// `${timestamp}.${body}` with the flow's signing secret, sent as
// `X-Majan-Signature: sha256=<hex>` with `X-Majan-Timestamp: <unix seconds>`.

export interface VerifyWebhookOptions {
  /** The flow's signing secret, from the panel. */
  secret: string
  /** The raw request body, exactly as received (not re-serialized JSON). */
  body: string | Uint8Array
  /** `X-Majan-Signature` header. */
  signature: string | null | undefined
  /** `X-Majan-Timestamp` header. */
  timestamp: string | null | undefined
  /** Oldest accepted request, in seconds; 300 by default. */
  toleranceSeconds?: number
  /** Current time in seconds (for tests). */
  now?: number
}

const encoder = new TextEncoder()

function toHex(bytes: ArrayBuffer): string {
  return Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, '0')).join('')
}

/** Compares two strings in time that does not depend on where they differ. */
function sameText(a: string, b: string): boolean {
  if (a.length !== b.length) return false
  let diff = 0
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i)
  return diff === 0
}

/** The signature Majan sends for this body and timestamp. */
export async function signWebhook(secret: string, timestamp: number, body: string | Uint8Array): Promise<string> {
  const key = await crypto.subtle.importKey('raw', encoder.encode(secret), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
  const raw = typeof body === 'string' ? encoder.encode(body) : body
  const text = new Uint8Array(encoder.encode(`${timestamp}.`).length + raw.length)
  text.set(encoder.encode(`${timestamp}.`))
  text.set(raw, text.length - raw.length)
  return `sha256=${toHex(await crypto.subtle.sign('HMAC', key, text))}`
}

/**
 * True when the request was signed with `secret` and is recent. Pass the
 * raw body: parsing and serializing JSON again changes the bytes.
 */
export async function verifyWebhook(options: VerifyWebhookOptions): Promise<boolean> {
  const { secret, body, signature, timestamp } = options
  if (!secret || !signature || !timestamp || !/^\d{1,12}$/.test(timestamp)) return false
  const ts = Number(timestamp)
  const now = options.now ?? Math.floor(Date.now() / 1000)
  if (Math.abs(now - ts) > (options.toleranceSeconds ?? 300)) return false
  return sameText(await signWebhook(secret, ts, body), signature.trim())
}
