import { ApiError, auth } from '@/lib/api'
import type { FileItem } from '@/lib/types'

/** Files above this size go through resumable uploads (tus) in chunks. */
export const RESUMABLE_FROM = 8 * 1024 * 1024
const CHUNK = 8 * 1024 * 1024
const RETRIES = [1000, 3000, 6000, 10000]
const ENDPOINT = '/api/v1/admin/uploads'

const b64 = (s: string) => btoa(String.fromCharCode(...new TextEncoder().encode(s)))
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))
// The same file picked again (even after a reload) continues where it stopped.
const keyFor = (f: File, folder: string) => `majan.upload:${f.name}:${f.size}:${f.lastModified}:${folder}`

async function call(method: string, url: string, headers: Record<string, string> = {}, body?: Blob): Promise<Response> {
  return fetch(url, { method, body, headers: { 'Tus-Resumable': '1.0.0', Accept: 'application/json', ...auth.headers(), ...headers } })
}

async function fail(res: Response): Promise<never> {
  let message = res.statusText
  try {
    message = (await res.json()).message ?? message
  } catch {
    /* empty or non-JSON body */
  }
  throw new ApiError(res.status, message)
}

/** Where the server's copy of `url` stands, or null when it is gone. */
async function offsetOf(url: string, size: number): Promise<number | null> {
  const res = await call('HEAD', url)
  if (!res.ok || res.headers.get('upload-length') !== String(size)) return null
  return Number(res.headers.get('upload-offset'))
}

async function finished(url: string): Promise<FileItem> {
  const res = await call('GET', url)
  if (!res.ok) await fail(res)
  const file = (await res.json()).data.file as FileItem | null
  if (!file) throw new ApiError(500, 'upload finished without a file')
  return file
}

/** Uploads `file` in chunks; a cut connection retries from the server's offset. */
export async function resumableUpload(file: File, folder: string, onProgress?: (sent: number, total: number) => void): Promise<FileItem> {
  const key = keyFor(file, folder)
  let url = localStorage.getItem(key)
  let offset = url ? await offsetOf(url, file.size) : null
  if (url === null || offset === null) {
    const meta = [`filename ${b64(file.name)}`, ...(folder ? [`folder ${b64(folder)}`] : [])].join(',')
    const res = await call('POST', ENDPOINT, { 'Upload-Length': String(file.size), 'Upload-Metadata': meta })
    if (res.status !== 201) await fail(res)
    url = new URL(res.headers.get('location') ?? '', window.location.origin).pathname
    offset = 0
    localStorage.setItem(key, url)
  }
  onProgress?.(offset, file.size)
  let tries = 0
  while (offset < file.size || file.size === 0) {
    let res: Response | null = null
    try {
      res = await call('PATCH', url, { 'Upload-Offset': String(offset), 'Content-Type': 'application/offset+octet-stream' }, file.slice(offset, offset + CHUNK))
    } catch {
      res = null // network error: retry below
    }
    if (res && res.status === 204) {
      tries = 0
      offset = Number(res.headers.get('upload-offset'))
      onProgress?.(offset, file.size)
      if (res.headers.get('x-majan-file-id')) break
      continue
    }
    // Conflicts, busy uploads and network errors: ask where the server is, then go on.
    const retryable = !res || res.status === 409 || res.status === 423 || res.status >= 500
    if (!retryable || tries >= RETRIES.length) {
      localStorage.removeItem(key)
      if (res) await fail(res)
      throw new ApiError(0, 'the connection was lost')
    }
    await sleep(RETRIES[tries++])
    const now = await offsetOf(url, file.size)
    if (now === null) {
      localStorage.removeItem(key)
      throw new ApiError(410, 'the upload expired; start again')
    }
    offset = now
  }
  localStorage.removeItem(key)
  return finished(url)
}
