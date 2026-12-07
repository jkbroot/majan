# @majan/plugin-sdk

Write Majan plugins in JavaScript: operations with typed inputs that flows and custom endpoints call, and panel extensions (field interfaces, layouts, modules). [العربية في الأسفل](#بالعربية)

```js
// plugin.js
/** @type {import('@majan/plugin-sdk').PluginDefinition} */
export default {
  id: 'saudi_tools',
  version: '1.0.0',
  name: { ar: 'أدوات سعودية', en: 'Saudi tools' },
  operations: {
    vat: {
      input: {
        amount: { type: 'number', required: true, min: 0 },
        rate: { type: 'number', default: 0.15 },
      },
      run(input) {
        const vat = Math.round(input.amount * input.rate * 100) / 100
        return { vat, total: input.amount + vat }
      },
    },
  },
}
```

```bash
npx majan-plugin build                                   # plugin.js → plugin.json
npx majan-plugin run vat '{"amount": 100}'               # runs locally like the server does
MAJAN_TOKEN=... npx majan-plugin install --url https://cms.example.com
```

Or upload `plugin.json` on the panel's **Plugins** page. Installing needs a platform super admin.

## Using a plugin

In a flow, add a **Plugin** step. Only `input` is rendered with templates; the plugin code never is:

```json
{"op": "plugin", "plugin": "saudi_tools", "operation": "vat", "input": {"amount": "{{ $trigger.payload.total }}"}}
```

Later steps read the result as `{{ step_id.vat }}`. In a custom endpoint, choose the **Plugin operation** handler: it receives the endpoint's validated input and its result is the response.

## Rules

- `run` must be **self-contained**: it sees `input` and standard JavaScript only. The SDK sends the function's own source text, so variables, imports or helpers from outside the function do not exist on the server. `majan-plugin run` runs the built code in an empty context, so such mistakes show up locally as `ReferenceError`.
- Plain synchronous functions only (arrow, `function`, or `run(input) {}`); no `async`, generators or classes. Return JSON.
- The sandbox has no network, files, environment variables, data access or real clock (`Date.now()` is fixed and `Math.random()` is seeded). A plugin computes; flows and endpoints read and write data under normal permissions.
- Limits: 2 s per run by default (`timeout_ms`, up to 10 s), 64 KB per operation, 512 KB per plugin, 50 operations, 50 inputs per operation.
- Input types: `string`, `integer`, `number`, `boolean`, `phone`, `email`, `object`, `array`, with `required`, `default`, `min`, `max` (value, text length or list length) and `one_of`. Unknown keys are dropped before `run`.
- `id` is lower_snake_case and may not start with `majan_`; `version` is `1.2.3`. Installing the same `id` again upgrades it; the server refuses an upgrade that removes an operation a flow or endpoint still uses, and refuses to remove a plugin that is in use.

## API

| Export | What it does |
|---|---|
| `definePlugin(def)`, `operation(op)` | Identity helpers for editor types |
| `buildManifest(def)` | Checks a definition and returns the manifest |
| `runLocal(manifest, op, input)` | Checks the input contract and runs the operation in an empty context with its time limit |
| `checkContract(contract, input)` | The input checks on their own |
| `install(manifest, { url, token })` | `PUT /api/v1/admin/plugins/{id}` |
| `panelInterface`, `panelLayout`, `panelModule`, `access` | Identity helpers for the `panel` section |

## Panel extensions

A plugin can also carry panel extensions under `panel`: field **interfaces**, collection **layouts** and **modules** (pages of their own). A plugin may hold only panel extensions, without operations.

```js
import { access, definePlugin, panelInterface, panelLayout, panelModule } from '@majan/plugin-sdk'

export default definePlugin({
  id: 'panel_demo',
  version: '1.0.0',
  panel: {
    access: access({ read: ['*'], write: [] }),
    interfaces: { stars: panelInterface({ label: { en: 'Stars' }, types: ['integer'], file: './src/stars.js' }) },
    layouts: { timeline: panelLayout({ label: { en: 'Timeline' }, file: './src/timeline.js' }) },
    modules: { stats: panelModule({ label: { en: 'Stats' }, icon: 'chart-bar', file: './src/stats.js' }) },
  },
})
```

- Each entry takes `source` (text) or `file` (a path); `majan-plugin build` reads `file` relative to the plugin file and inlines it as `source`. In code, `buildManifest(def, { root })` does the same.
- A source is a **classic script** (no `import`/`export`) that runs in a sandboxed frame after the runtime: no cookies, storage or panel token, and no `fetch`, XHR or WebSocket (not "no network": a frame can still navigate itself, and WebRTC and DNS prefetch get past `connect-src`). The frame source is public, so it must hold no secrets. Its only way out is `window.majan`: `ready`, `context`, `on('value' | 'theme')`, `setValue`, `request(method, path, {query, body})`, `navigate`, `notify`, `resize`. Style it with `--majan-bg`, `--majan-fg`, `--majan-muted`, `--majan-border`, `--majan-primary`.
- `request` reaches exact routes only (`{id}` is digits): `GET /admin/items/{c}`, `/admin/items/{c}/aggregate`, `/admin/items/{c}/{id}`, `/admin/items/{c}/{id}/workflow` and `/admin/collections/{c}` for collections in `access.read` or `access.write`; `POST /admin/items/{c}` and `/admin/items/{c}/reorder`, `PATCH`/`DELETE /admin/items/{c}` and `/admin/items/{c}/{id}` for collections in `access.write`. `"*"` means user collections; `majan_*` names are refused. Query keys are those of the list and aggregate endpoints, with no dots and filters on the collection's own fields; writes take no query. Encrypted fields never reach extension code. Anything else is 403. Requests run as the signed-in admin, so their policies still apply. Limits: 50 messages a second per frame; 8 requests in flight and 120 a minute per plugin.
- Reference a field interface as `meta.interface = "ext:<plugin>.<name>"`, a layout as the collection's default `meta.layout = {"type": "extension", "extension": "<plugin>.<name>", "options": {}}` (set by platform admins; saved views cannot use extension layouts).
- Types for extension sources: `/// <reference types="@majan/plugin-sdk/panel" />`.
- Checked at build time: entry names `^[a-z][a-z0-9_]{0,39}$`; at most 20 entries per kind and at least one overall; labels with 1-20 locales (codes of letters, digits and `-`, at most 10) of at most 80 characters; interface `types` from the scalar field types without `encrypted` (`PANEL_FIELD_TYPES`); module `icon` a lucide name `^[a-z0-9-]{1,40}$`; at most 50 `access` entries each, no `majan_*`; sources compile as classic scripts; 1 MiB of panel source per plugin.

Full example: `examples/panel-demo` (a star rating interface, a timeline layout, a stats module). Guide in Arabic: `docs/extensions.ar.md` in the repository.

---

## Marketplace index

A Majan server can install plugins from a remote index (`MAJAN_MARKETPLACE_INDEX`). The index pins every plugin
file by size and sha256 and is signed with Ed25519; the server refuses an index whose signature does not match
`MAJAN_MARKETPLACE_KEY`. These commands build and sign one:

```bash
npx majan-plugin keygen --out ~/.majan                    # writes ~/.majan/marketplace.key (0600), prints the public key
npx majan-plugin build --out panel_demo-1.0.0.json
npx majan-plugin index add panel_demo-1.0.0.json --url https://plugins.example.com/panel_demo-1.0.0.json --meta meta.json
npx majan-plugin index sign --key ~/.majan/marketplace.key   # writes index.json.sig
npx majan-plugin index verify --pub <public key>            # checks it the way the server will
```

| Command | What it does |
|---|---|
| `keygen [--out dir]` | Writes `marketplace.key` (PKCS#8 PEM, mode 0600, never replaced) and prints the public key as base64 of the raw 32 bytes. The private key is never printed. |
| `index add <plugin.json> --url U [--index index.json] [--meta meta.json]` | Takes size and sha256 from the exact file bytes and adds the version, creating the index if needed. Adding the same bytes again changes nothing; a listed version with a different sha256 is refused (publish a new version). |
| `index sign --key K [--index index.json]` | Checks the index, moves `updated_at` forward (now, and always at least a second past the previous value), rewrites `index.json` and signs its exact bytes into `index.json.sig`. |
| `index verify --pub B64 [--index index.json]` | Checks `index.json.sig` against the index bytes and the public key, then the limits. |

- The plugin file you upload must be byte for byte the one you added; any change breaks its sha256.
- The server refuses an index whose `updated_at` is older than the newest it accepted (`index_stale`), so an old signed
  index cannot be replayed. `add` (when it changes the index) and `sign` always move `updated_at` forward.
- The index URL must have no query, fragment or credentials: the signature is fetched from the same URL plus `.sig`.
- `meta.json` may hold `name`, `description` (locale maps, over the manifest's own), `author`, `homepage`, `license`
  and `tags`. Unknown keys are refused.
- The index is written as 2-space JSON with a trailing newline. Sign after every change: any edit, even whitespace,
  invalidates the signature. Plugins are sorted by id, versions newest first; "latest" is the highest version.
- Limits checked before writing or signing: 2 MiB index, 500 plugins, 50 versions per plugin, 8 MiB per plugin
  file, 20 locales, names 80 and descriptions 500 characters, author and license 80, at most 10 tags of `[a-z0-9-]`
  up to 30 characters, https URLs (http only with `MAJAN_MARKETPLACE_ALLOW_PRIVATE=true`, for local tests).
- Keep `marketplace.key` out of git (`*.key` is ignored here) and back it up: a lost key means a new public key on
  every server.

A signed sample lives in `examples/marketplace`. Library functions: `addToIndex`, `checkIndex`, `parseIndex`,
`encodeIndex`, `compareVersions`, `latestVersion`, `generateKeys`, `signBytes`, `verifyBytes`.

## بالعربية

الإضافة مجموعة عمليات بلغة JavaScript، لكل عملية مدخلات محددة الأنواع ودالة `run(input)`. تستعملها التدفقات (خطوة **إضافة**) والواجهات المخصّصة (معالج **عملية من إضافة**).

- `npx majan-plugin build` يبني `plugin.json` من `plugin.js`.
- `npx majan-plugin run vat '{"amount": 100}'` يشغّل العملية على جهازك بنفس قيود الخادم.
- `MAJAN_TOKEN=... npx majan-plugin install --url https://cms.example.com` يثبّتها، أو ارفع `plugin.json` من صفحة **الإضافات** في اللوحة. التثبيت للمدير الخارق للمنصة فقط.

القواعد:

- الدالة `run` **مستقلة بذاتها**: لا ترى إلا `input` و JavaScript القياسية. تُرسل الحزمة نص الدالة نفسه، فأي متغير أو استيراد من خارجها غير موجود على الخادم، ويظهر الخطأ محلياً عند `majan-plugin run`.
- دوال متزامنة فقط، والنتيجة JSON.
- البيئة معزولة: لا شبكة ولا ملفات ولا متغيرات بيئة ولا وصول للبيانات، والوقت ثابت. الإضافة تحسب فقط، والتدفقات والواجهات هي التي تقرأ البيانات وتكتبها بالصلاحيات المعتادة.
- الحدود: ثانيتان لكل تشغيل افتراضياً (حتى 10 ثوانٍ)، و 64KB لكل عملية، و 512KB لكل إضافة، و 50 عملية.
- إعادة تثبيت نفس `id` ترقية، ويرفض الخادم ترقية تحذف عملية مستعملة، ويرفض حذف إضافة مستعملة.

مثال كامل في `examples/saudi-tools`: ضريبة القيمة المضافة، والتحقق من الآيبان السعودي ورقم الهوية الوطنية.

### إضافات اللوحة

تحمل الإضافة أيضًا في `panel` واجهات حقول وعروضًا للمجموعات ووحدات (صفحات مستقلة)، تعمل في إطار معزول بلا `fetch` ولا XHR ولا تتكلم مع اللوحة إلا عبر `window.majan`، ولا تطلب إلا عناصر المجموعات المذكورة في `access` وبصلاحيات المشرف الداخل. `majan-plugin build` يضع نص ملفات `file` في `source`. المثال في `examples/panel-demo`، والدليل الكامل في `docs/extensions.ar.md`.

### متجر الإضافات

لنشر إضافاتك في فهرس يثبّت منه خادم مجان: أنشئ مفتاحًا بـ `majan-plugin keygen` (يُكتب `marketplace.key` بصلاحية 0600 ويُطبع المفتاح العام)، ثم أضف كل ملف `plugin.json` بـ `majan-plugin index add` مع رابط https الذي سيُرفع إليه، ثم وقّع بـ `majan-plugin index sign`، وتحقق بـ `majan-plugin index verify`. الفهرس يثبّت حجم كل ملف وبصمته sha256، والتوقيع على بايتات الملف كما هي، فوقّع بعد كل تعديل. مثال موقّع في `examples/marketplace`، والدليل الكامل في `docs/marketplace.ar.md`.
