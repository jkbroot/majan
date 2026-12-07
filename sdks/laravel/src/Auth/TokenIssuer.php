<?php

namespace Majan\Laravel\Auth;

use Illuminate\Contracts\Auth\Authenticatable;
use InvalidArgumentException;

/**
 * Issues short-lived HS256 JWTs that Majan accepts for app users
 * ([external_jwt] in majan.toml). No external JWT library needed.
 */
class TokenIssuer
{
    public function __construct(private array $config) {}

    public function issue(Authenticatable $user, array $claims = []): string
    {
        $secret = (string) ($this->config['secret'] ?? '');
        if (strlen($secret) < 32) {
            throw new InvalidArgumentException('majan.jwt.secret must be at least 32 characters.');
        }

        $now = time();
        $payload = array_filter([
            'iss' => $this->config['issuer'] ?? null,
            'aud' => $this->config['audience'] ?? null,
            'sub' => (string) $user->getAuthIdentifier(),
            'email' => $user->email ?? null,
            'name' => $user->name ?? null,
            'majan_role' => $this->role($user),
            'iat' => $now,
            'exp' => $now + (int) ($this->config['ttl'] ?? 900),
        ], fn ($v) => $v !== null) + $claims;

        $segments = [
            self::base64Url(json_encode(['alg' => 'HS256', 'typ' => 'JWT'])),
            self::base64Url(json_encode($payload, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)),
        ];
        $segments[] = self::base64Url(hash_hmac('sha256', implode('.', $segments), $secret, true));

        return implode('.', $segments);
    }

    private function role(Authenticatable $user): ?string
    {
        $resolver = $this->config['role'] ?? null;

        return is_callable($resolver) ? $resolver($user) : null;
    }

    public static function base64Url(string $data): string
    {
        return rtrim(strtr(base64_encode($data), '+/', '-_'), '=');
    }
}
