<?php

namespace Majan\Laravel\Tests\Unit;

use Majan\Laravel\Exceptions\MajanException;
use Majan\Laravel\Facades\Majan;
use Majan\Laravel\Tests\TestCase;
use Illuminate\Foundation\Auth\User;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;

class BuilderTest extends TestCase
{
    public function test_compiles_filters_sort_and_relations(): void
    {
        $q = Majan::collection('posts')
            ->where('status', 'published')
            ->where('price', '>', 10)
            ->whereIn('id', [1, 2])
            ->orWhere(fn ($g) => $g->whereNull('slug')->where('views', '>=', 5))
            ->whereHas('author', fn ($a) => $a->where('name', 'سارة'))
            ->with('author.name', 'tags.*')
            ->orderByDesc('created_at')
            ->limit(1000)
            ->locale('ar')
            ->toQuery();

        $this->assertSame('*,author.name,tags.*', $q['fields']);
        $this->assertSame('-created_at', $q['sort']);
        $this->assertSame(500, $q['limit'], 'limit is capped like the server');
        $filter = json_decode($q['filter'], true);
        $this->assertSame(['status' => ['_eq' => 'published']], $filter['_and'][0]);
        $this->assertSame(['price' => ['_gt' => 10]], $filter['_and'][1]);
        $this->assertSame(['_or' => [['slug' => ['_null' => true]], ['views' => ['_gte' => 5]]]], $filter['_and'][3]);
        $this->assertSame(['author' => ['_some' => ['name' => ['_eq' => 'سارة']]]], $filter['_and'][4]);
    }

    public function test_rejects_bad_names_and_operators(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        Majan::collection('posts; drop');
    }

    public function test_sends_api_key_and_maps_errors(): void
    {
        config(['majan.api_key' => 'majan_key']);
        Http::fake([
            '*/api/v1/items/posts?*' => Http::response(['data' => [['id' => 1, 'title' => 'Hi']], 'meta' => ['total' => 1]]),
            '*/api/v1/items/posts' => Http::response(['message' => 'invalid value for field `title`: required'], 422),
        ]);

        $rows = Majan::collection('posts')->where('status', 'draft')->get();
        $this->assertSame('Hi', $rows->first()['title']);
        Http::assertSent(fn (Request $r) => $r->hasHeader('X-Api-Key', 'majan_key') && str_contains(urldecode($r->url()), '"status":{"_eq":"draft"}'));

        try {
            Majan::collection('posts')->create([]);
            $this->fail('expected an exception');
        } catch (MajanException $e) {
            $this->assertTrue($e->isValidation());
            $this->assertStringContainsString('required', $e->getMessage());
        }
    }

    public function test_runs_graphql_and_maps_errors(): void
    {
        Http::fake([
            '*/api/v1/graphql' => Http::sequence()
                ->push(['data' => ['posts' => [['id' => 1]]]])
                ->push(['data' => null, 'errors' => [['message' => 'forbidden', 'extensions' => ['code' => 'FORBIDDEN', 'status' => 403]]]]),
        ]);

        $data = Majan::graphql('query Q($n: Int) { posts(limit: $n) { id } }', ['n' => 1]);
        $this->assertSame(1, $data['posts'][0]['id']);
        Http::assertSent(fn (Request $r) => $r->method() === 'POST' && $r['variables'] === ['n' => 1] && str_contains($r['query'], 'posts(limit: $n)'));

        try {
            Majan::graphql('{ secret { id } }');
            $this->fail('expected an exception');
        } catch (MajanException $e) {
            $this->assertTrue($e->isForbidden());
            $this->assertSame('FORBIDDEN', $e->body['errors'][0]['extensions']['code']);
        }
    }

    public function test_acts_as_a_user_with_a_signed_token(): void
    {
        Http::fake(['*' => Http::response(['data' => []])]);
        $user = (new User)->forceFill(['id' => 7, 'email' => 'u@shop.test', 'name' => 'U']);

        Majan::as($user)->collection('orders')->get();

        Http::assertSent(function (Request $r) {
            [$h, $p, $s] = explode('.', substr($r->header('Authorization')[0], 7));
            $claims = json_decode(base64_decode(strtr($p, '-_', '+/')), true);
            $valid = hash_equals(rtrim(strtr(base64_encode(hash_hmac('sha256', "$h.$p", config('majan.jwt.secret'), true)), '+/', '-_'), '='), $s);

            return $valid && $claims['sub'] === '7' && $claims['iss'] === 'https://shop.test' && $claims['exp'] > time();
        });
    }

    public function test_signs_webhook_triggers(): void
    {
        config(['majan.webhooks.new_order' => 'hook-secret']);
        Http::fake(['*' => Http::response(['run' => 5], 202)]);

        $this->assertSame(5, Majan::trigger('new_order', ['order' => 77])['run']);

        Http::assertSent(fn (Request $r) => $r->hasHeader('X-Majan-Signature', hash_hmac('sha256', '{"order":77}', 'hook-secret')));
    }
}
