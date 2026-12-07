# @majan/plugin-sdk

Write Majan plugins in JavaScript: operations with typed inputs that flows and custom endpoints call. [العربية في الأسفل](#بالعربية)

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
