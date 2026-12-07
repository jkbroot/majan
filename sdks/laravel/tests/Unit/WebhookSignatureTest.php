<?php

namespace Majan\Laravel\Tests\Unit;

use Majan\Laravel\Webhooks\WebhookSignature;
use PHPUnit\Framework\TestCase;

class WebhookSignatureTest extends TestCase
{
    // Same value as the server's unit test (openssl dgst -sha256 -hmac secret).
    private const SIG = 'sha256=49f24e537407743fa4a0242bb63b94b9a47ee99cbbe071ccd8a22550ae411686';

    public function test_matches_the_server_signature(): void
    {
        $this->assertSame(self::SIG, WebhookSignature::sign('secret', 1700000000, '{"a":1}'));
    }

    public function test_verifies_fresh_signed_requests_only(): void
    {
        $ok = fn (array $o = []) => WebhookSignature::verify(
            $o['secret'] ?? 'secret', $o['body'] ?? '{"a":1}', array_key_exists('sig', $o) ? $o['sig'] : self::SIG,
            $o['ts'] ?? '1700000000', $o['tolerance'] ?? 300, $o['now'] ?? 1700000100,
        );
        $this->assertTrue($ok());
        $this->assertFalse($ok(['secret' => 'other']));
        $this->assertFalse($ok(['body' => '{"a":2}']));
        $this->assertFalse($ok(['sig' => null]));
        $this->assertFalse($ok(['ts' => 'x']));
        $this->assertFalse($ok(['now' => 1700000301]));
        $this->assertTrue($ok(['now' => 1700000301, 'tolerance' => 600]));
    }
}
