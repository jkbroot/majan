#!/usr/bin/env node
/**
 * majan-plugin build [entry] [--out file]   build the manifest (default: plugin.js → plugin.json)
 * majan-plugin run <operation> [json] [--manifest file]   run an operation locally
 * majan-plugin install [--manifest file] [--url URL]   install on a server (token in MAJAN_TOKEN)
 * majan-plugin keygen --out <dir>   marketplace signing key (marketplace.key, mode 0600)
 * majan-plugin index add|sign|verify ...   build, sign and check a marketplace index
 */
import { readFile, rename, stat, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

import {
  addToIndex,
  buildManifest,
  emptyIndex,
  encodeIndex,
  generateKeys,
  install,
  loadPrivateKey,
  type Manifest,
  parseIndex,
  type PluginDefinition,
  PluginError,
  type PluginMeta,
  runLocal,
  signBytes,
  touchIndex,
  verifyBytes,
} from './index.js'

const USAGE = `majan-plugin: build, test and install Majan plugins

  majan-plugin build [entry.js] [--out plugin.json]
  majan-plugin run <operation> ['{"input": "json"}'] [--manifest plugin.json]
  majan-plugin install [--manifest plugin.json] [--url http://localhost:8080]

  majan-plugin keygen [--out .]
  majan-plugin index add <plugin.json> --url <artifact url> [--index index.json] [--meta meta.json]
  majan-plugin index sign --key marketplace.key [--index index.json]
  majan-plugin index verify --pub <base64 public key> [--index index.json]

install reads a platform super admin token from the MAJAN_TOKEN environment variable.
Index URLs must be https; MAJAN_MARKETPLACE_ALLOW_PRIVATE=true also accepts http (local tests only).`

const KEY_FILE = 'marketplace.key'
const allowHttp = () => process.env.MAJAN_MARKETPLACE_ALLOW_PRIVATE === 'true'

function flag(args: string[], name: string, fallback: string): string {
  const i = args.indexOf(name)
  if (i === -1) return fallback
  const v = args[i + 1]
  if (!v) throw new PluginError(`${name} needs a value`)
  args.splice(i, 2)
  return v
}

async function loadManifest(path: string): Promise<Manifest> {
  try {
    return JSON.parse(await readFile(path, 'utf8')) as Manifest
  } catch (e) {
    throw new PluginError(`cannot read ${path}: ${(e as Error).message} (run majan-plugin build first)`)
  }
}

async function readBytes(path: string, what: string): Promise<Buffer> {
  try {
    return await readFile(path)
  } catch (e) {
    throw new PluginError(`cannot read ${what} ${path}: ${(e as NodeJS.ErrnoException).code ?? (e as Error).message}`)
  }
}

async function exists(path: string): Promise<boolean> {
  return stat(path).then(
    () => true,
    () => false,
  )
}

// Writes next to the target, then renames, so a reader never sees half a file.
async function writeAtomic(path: string, bytes: Buffer | string): Promise<void> {
  const tmp = `${path}.tmp-${process.pid}`
  await writeFile(tmp, bytes)
  await rename(tmp, path)
}

async function keygen(args: string[]): Promise<void> {
  const dir = flag(args, '--out', '.')
  const path = join(dir, KEY_FILE)
  const keys = generateKeys()
  try {
    // 'wx' refuses to replace an existing key: losing it would orphan every signed index.
    await writeFile(path, keys.privateKeyPem, { flag: 'wx', mode: 0o600 })
  } catch (e) {
    const code = (e as NodeJS.ErrnoException).code
    if (code === 'EEXIST') throw new PluginError(`${path} already exists; move it away first if you really want a new key`)
    throw new PluginError(`cannot write ${path}: ${code ?? (e as Error).message}`)
  }
  console.log(`private key → ${path} (mode 0600; keep it secret and out of git)`)
  console.log('public key (set MAJAN_MARKETPLACE_KEY to this):')
  console.log(keys.publicKey)
}

async function indexCommand(args: string[]): Promise<void> {
  const sub = args.shift()
  const indexPath = flag(args, '--index', 'index.json')
  switch (sub) {
    case 'add': {
      const url = flag(args, '--url', '')
      const metaPath = flag(args, '--meta', '')
      const file = args[0]
      if (!file) throw new PluginError('name the plugin file: majan-plugin index add plugin.json --url https://...')
      if (!url) throw new PluginError('--url is required: where the exact bytes of the plugin file will be served')
      const artifact = await readBytes(file, 'plugin file')
      let meta: PluginMeta | undefined
      if (metaPath) {
        try {
          meta = JSON.parse((await readBytes(metaPath, 'meta file')).toString('utf8')) as PluginMeta
        } catch (e) {
          if (e instanceof PluginError) throw e
          throw new PluginError(`the meta file ${metaPath} is not valid JSON: ${(e as Error).message}`)
        }
      }
      const current = (await exists(indexPath))
        ? parseIndex(await readBytes(indexPath, 'index'), { allowHttp: allowHttp() })
        : emptyIndex()
      const r = addToIndex(current, artifact, { url, meta, allowHttp: allowHttp() })
      if (!r.changed && (await exists(indexPath))) {
        console.log(`${r.id} ${r.version} is already listed with the same sha256; ${indexPath} unchanged`)
        return
      }
      await writeAtomic(indexPath, encodeIndex(r.index, { allowHttp: allowHttp() }))
      console.log(`${r.id} ${r.version} (${r.size} bytes, sha256 ${r.sha256}) → ${indexPath}`)
      if (await exists(`${indexPath}.sig`)) console.log(`${indexPath}.sig is now stale: sign the index again`)
      return
    }
    case 'sign': {
      const keyPath = flag(args, '--key', KEY_FILE)
      const info = await stat(keyPath).catch(() => null)
      if (!info) throw new PluginError(`cannot read key ${keyPath}`)
      if (process.platform !== 'win32' && (info.mode & 0o077) !== 0) {
        console.error(`warning: ${keyPath} is readable by others; run chmod 600 ${keyPath}`)
      }
      const key = loadPrivateKey(await readBytes(keyPath, 'key'))
      // Every signing moves updated_at forward: the server refuses an index
      // older than the newest it accepted, so an old signed index cannot be replayed.
      const index = touchIndex(parseIndex(await readBytes(indexPath, 'index'), { allowHttp: allowHttp() }))
      const bytes = encodeIndex(index, { allowHttp: allowHttp() })
      const sig = signBytes(bytes, key) + '\n'
      await writeAtomic(indexPath, bytes)
      await writeAtomic(`${indexPath}.sig`, sig)
      console.log(`signed ${indexPath} (${bytes.length} bytes, updated_at ${index.updated_at}) → ${indexPath}.sig`)
      return
    }
    case 'verify': {
      const pub = flag(args, '--pub', '')
      if (!pub) throw new PluginError('--pub is required: the base64 public key printed by keygen')
      const bytes = await readBytes(indexPath, 'index')
      const sig = (await readBytes(`${indexPath}.sig`, 'signature')).toString('utf8')
      if (!verifyBytes(bytes, sig, pub)) throw new PluginError(`${indexPath}.sig does not match ${indexPath} and this public key`)
      const index = parseIndex(bytes, { allowHttp: allowHttp() })
      console.log(`signature ok: ${indexPath} (${index.plugins.length} plugin(s))`)
      return
    }
    default:
      throw new PluginError('use: majan-plugin index add | sign | verify (see majan-plugin help)')
  }
}

async function main(argv: string[]): Promise<void> {
  const args = [...argv]
  const cmd = args.shift()
  switch (cmd) {
    case 'build': {
      const out = flag(args, '--out', 'plugin.json')
      const entry = resolve(args[0] ?? 'plugin.js')
      const mod = (await import(pathToFileURL(entry).href)) as { default?: PluginDefinition }
      const manifest = buildManifest(mod.default as PluginDefinition, { root: dirname(entry) })
      await writeFile(out, JSON.stringify(manifest, null, 2) + '\n')
      const p = manifest.panel
      const ext = p ? Object.keys(p.interfaces ?? {}).length + Object.keys(p.layouts ?? {}).length + Object.keys(p.modules ?? {}).length : 0
      console.log(
        `${manifest.id} ${manifest.version}: ${Object.keys(manifest.operations).length} operation(s)` +
          (ext ? `, ${ext} panel extension(s)` : '') +
          ` → ${out}`,
      )
      return
    }
    case 'run': {
      const file = flag(args, '--manifest', 'plugin.json')
      const [op, raw] = args
      if (!op) throw new PluginError('name the operation to run')
      const input = raw ? (JSON.parse(raw) as Record<string, unknown>) : {}
      console.log(JSON.stringify(runLocal(await loadManifest(file), op, input), null, 2))
      return
    }
    case 'install': {
      const file = flag(args, '--manifest', 'plugin.json')
      const url = flag(args, '--url', process.env.MAJAN_URL ?? 'http://localhost:8080')
      const token = process.env.MAJAN_TOKEN
      if (!token) throw new PluginError('set MAJAN_TOKEN to a platform super admin token')
      const manifest = await loadManifest(file)
      await install(manifest, { url, token })
      console.log(`installed ${manifest.id} ${manifest.version} on ${url}`)
      return
    }
    case 'keygen':
      return keygen(args)
    case 'index':
      return indexCommand(args)
    default:
      console.log(USAGE)
      if (cmd && cmd !== 'help' && cmd !== '--help') process.exitCode = 1
  }
}

main(process.argv.slice(2)).catch((e: unknown) => {
  console.error(e instanceof PluginError || e instanceof SyntaxError ? `error: ${e.message}` : e)
  process.exitCode = 1
})
