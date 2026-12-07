<?php

namespace Majan\Laravel\Webhooks;

use Illuminate\Http\Request;

/**
 * Checks requests signed by a Majan flow (a webhook made in the panel, or a
 * `request` step with `sign`). The signature is the hex HMAC-SHA256 of
 * "{timestamp}.{raw body}" with the flow's signing secret, sent as
 * `X-Majan-Signature: sha256=<hex>` with `X-Majan-Timestamp`.
 */
class WebhookSignature
{
    public static function sign(string $secret, int $timestamp, string $body): string
    {
        return 'sha256='.hash_hmac('sha256', $timestamp.'.'.$body, $secret);
    }

    /** True when the raw body was signed with $secret within $tolerance seconds. */
    public static function verify(string $secret, string $body, ?string $signature, ?string $timestamp, int $tolerance = 300, ?int $now = null): bool
    {
        if ($secret === '' || $signature === null || $timestamp === null || ! preg_match('/^\d{1,12}$/', $timestamp)) {
            return false;
        }
        if (abs(($now ?? time()) - (int) $timestamp) > $tolerance) {
            return false;
        }

        return hash_equals(self::sign($secret, (int) $timestamp, $body), trim($signature));
    }

    /** Checks a Laravel request (its raw content and headers). */
    public static function verifyRequest(Request $request, string $secret, int $tolerance = 300): bool
    {
        return self::verify($secret, $request->getContent(), $request->header('X-Majan-Signature'), $request->header('X-Majan-Timestamp'), $tolerance);
    }
}
