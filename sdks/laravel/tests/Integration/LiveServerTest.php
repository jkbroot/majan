<?php

namespace Majan\Laravel\Tests\Integration;

use Majan\Laravel\Facades\Majan;
use Majan\Laravel\Tests\TestCase;
use Illuminate\Foundation\Auth\User;

/** Runs against a real Majan server when MAJAN_URL and MAJAN_JWT_SECRET are set. */
class LiveServerTest extends TestCase
{
    protected function setUp(): void
    {
        parent::setUp();
        if (! getenv('MAJAN_URL') || ! getenv('MAJAN_JWT_SECRET')) {
            $this->markTestSkipped('Set MAJAN_URL and MAJAN_JWT_SECRET to run against a live server.');
        }
    }

    public function test_reads_published_posts_publicly_and_as_a_user(): void
    {
        $public = Majan::collection('posts')->select('id', 'title', 'status')->orderByDesc('id')->limit(5)->get();
        $this->assertNotEmpty($public);
        $this->assertTrue($public->every(fn ($p) => $p['status'] === 'published'), 'the public policy only shows published posts');

        $user = (new User)->forceFill(['id' => 'laravel-it-1', 'email' => 'it@shop.test', 'name' => 'Integration']);
        $me = Majan::as($user)->endpoint('GET', '/time');
        $this->assertSame('public', $me['data']['caller'], 'the /time endpoint is public');
        $this->assertNotEmpty(Majan::tokenFor($user));
    }

    public function test_calls_a_custom_endpoint_with_an_api_key(): void
    {
        if (! getenv('MAJAN_API_KEY')) {
            $this->markTestSkipped('Set MAJAN_API_KEY to test API-key endpoints.');
        }
        config(['majan.api_key' => getenv('MAJAN_API_KEY')]);
        $res = Majan::endpoint('POST', '/orders/9/check', ['phone' => '0551234567']);
        $this->assertSame(['order' => 9, 'phone' => '+966551234567'], $res['data']);
    }
}
