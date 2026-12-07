// An example plugin: Saudi VAT, IBAN and national ID checks.
// Build: npx majan-plugin build   Try: npx majan-plugin run vat '{"amount": 100}'
// Each `run` must be self-contained: it sees only `input` and standard JavaScript.

/** @type {import('@majan/plugin-sdk').PluginDefinition} */
export default {
  id: 'saudi_tools',
  version: '1.0.0',
  name: { ar: 'أدوات سعودية', en: 'Saudi tools' },
  description: {
    ar: 'ضريبة القيمة المضافة، والتحقق من الآيبان السعودي ورقم الهوية الوطنية.',
    en: 'VAT, and checks for Saudi IBANs and national ID numbers.',
  },
  operations: {
    vat: {
      label: { ar: 'ضريبة القيمة المضافة', en: 'VAT' },
      description: { ar: 'يحسب الضريبة والإجمالي لمبلغ قبل الضريبة.', en: 'VAT and total for an amount before tax.' },
      input: {
        amount: { type: 'number', required: true, min: 0 },
        rate: { type: 'number', default: 0.15, min: 0, max: 1 },
      },
      run(input) {
        const round = (n) => Math.round(n * 100) / 100
        const vat = round(input.amount * input.rate)
        return { amount: round(input.amount), vat, total: round(input.amount + vat) }
      },
    },
    valid_iban: {
      label: { ar: 'التحقق من الآيبان', en: 'Check an IBAN' },
      input: { iban: { type: 'string', required: true, max: 64 } },
      run(input) {
        const iban = input.iban.replace(/\s+/g, '').toUpperCase()
        if (!/^SA\d{22}$/.test(iban)) return { valid: false, reason: 'format' }
        const moved = iban.slice(4) + iban.slice(0, 4)
        const digits = moved.replace(/[A-Z]/g, (c) => String(c.charCodeAt(0) - 55))
        let rest = 0
        for (const d of digits) rest = (rest * 10 + Number(d)) % 97
        return { valid: rest === 1, iban, bank_code: iban.slice(4, 6) }
      },
    },
    valid_national_id: {
      label: { ar: 'التحقق من رقم الهوية', en: 'Check a national ID' },
      input: { id: { type: 'string', required: true, max: 20 } },
      run(input) {
        const id = input.id.trim()
        if (!/^[12]\d{9}$/.test(id)) return { valid: false, reason: 'format' }
        let sum = 0
        for (let i = 0; i < 10; i++) {
          let d = Number(id[i])
          if (i % 2 === 0) {
            d *= 2
            if (d > 9) d -= 9
          }
          sum += d
        }
        return { valid: sum % 10 === 0, kind: id[0] === '1' ? 'citizen' : 'resident' }
      },
    },
  },
}
