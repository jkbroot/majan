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
