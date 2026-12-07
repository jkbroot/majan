# majan/laravel

Laravel integration for [Majan](../../README.md): query collections with an Eloquent-like builder,
sign your users in to Majan, call custom APIs and trigger flows. Supports Laravel 11, 12 and 13.

```bash
composer require majan/laravel
php artisan vendor:publish --tag=majan-config
```

```env
MAJAN_URL=https://cms.example.com
MAJAN_API_KEY=majan_...            # server-to-server calls (Majan → Custom APIs → API keys)
MAJAN_JWT_SECRET=...              # same value as MAJAN_JWT_SECRET on the Majan server
MAJAN_JWT_AUDIENCE=majan
```

On the Majan side, enable `[external_jwt]` in `majan.toml` with `issuer = APP_URL`, `audience = "majan"`
and `secret_env = "MAJAN_JWT_SECRET"`.

## Querying

```php
use Majan\Laravel\Facades\Majan;

$posts = Majan::collection('posts')
    ->where('status', 'published')
    ->where('price', '>', 10)
    ->whereHas('author', fn ($q) => $q->where('name', 'Sara'))
    ->with('author.name', 'tags.label')
    ->locale('ar')
    ->latest()
    ->limit(20)
    ->get();                       // Illuminate\Support\Collection

$page = Majan::collection('posts')->paginate(perPage: 25, page: 2);   // ['data', 'total', ...]
$post = Majan::collection('posts')->find(42);
Majan::collection('posts')->create(['title' => ['ar' => 'مرحبا', 'en' => 'Hello'], 'tags' => [1, 2]]);
```

## Acting as your users

```php
// Runs with the user's Majan permissions (policies of their app role).
Majan::as(auth()->user())->collection('orders')->get();

// A token your frontend can send to Majan directly (Authorization: Bearer ...).
$token = Majan::tokenFor(auth()->user());
```

Map users to Majan roles in `config/majan.php` (`jwt.role`); Majan only honours roles listed in `allowed_roles`.

## Custom APIs and flows

```php
Majan::endpoint('POST', '/orders/42/check', ['phone' => '0551234567']);
Majan::trigger('new_order', ['order' => 42]);   // signed with config('majan.webhooks.new_order')

// GraphQL, with the same permissions as the REST API
$data = Majan::as($user)->graphql('query($n: Int) { posts(limit: $n) { id title author { name } } }', ['n' => 5]);
```

Errors throw `Majan\Laravel\Exceptions\MajanException` (`status`, `isValidation()`, `isForbidden()`).

## Receiving webhooks

Webhooks made in the panel are signed with the flow's secret:

```php
use Majan\Laravel\Webhooks\WebhookSignature;

abort_unless(WebhookSignature::verifyRequest($request, config('services.majan.webhook_secret')), 401);
```

## Testing

```bash
composer test                                   # unit tests (HTTP is faked)
MAJAN_URL=http://localhost:8080 MAJAN_JWT_SECRET=... MAJAN_API_KEY=... composer test   # + live server
```
