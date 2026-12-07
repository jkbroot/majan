# مَجان

**منصة واجهة خلفية مفتوحة المصدر (MIT)**: صمّم بياناتك، فتحصل فوراً على REST API آمن، وأدِر كل شيء من لوحة ثنائية اللغة (عربي/إنجليزي). مبنية بلغة Rust على [Laravel for Rust](https://laravel.com/rust)، ولوحتها بـ React.

- الخطة الكاملة ودراسة الجدوى: [docs/PLAN.ar.md](docs/PLAN.ar.md)
- التشغيل:

```bash
cp .env.example .env
cp majan.example.toml majan.toml
docker compose up -d --build
```

ثم افتح `http://localhost:8080`.
