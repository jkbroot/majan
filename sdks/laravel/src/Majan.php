<?php

namespace Majan\Laravel;

use Majan\Laravel\Auth\TokenIssuer;
use Majan\Laravel\Exceptions\MajanException;
use Majan\Laravel\Query\Builder;
use Illuminate\Contracts\Auth\Authenticatable;
use Illuminate\Http\Client\PendingRequest;
use Illuminate\Http\Client\Response;
use Illuminate\Support\Facades\Http;
use InvalidArgumentException;

/**
 * Entry point: `Majan::collection('posts')->where('status', 'published')->get()`.
 *
 * Requests run with, in order of preference: a token set with `withToken()`,
 * the user passed to `as()`, or the configured server API key.
 */
class Majan
{
    private ?string $token = null;

    public function __construct(private array $config, private TokenIssuer $issuer) {}

    /** A copy that acts as `$user` (their Majan permissions apply). */
    public function as(Authenticatable $user): static
    {
        return $this->withToken($this->issuer->issue($user));
    }

    /** A copy that uses an existing Majan or external token. */
    public function withToken(string $token): static
    {
        $clone = clone $this;
        $clone->token = $token;

        return $clone;
    }

    /** A JWT your frontend can send to Majan directly on behalf of `$user`. */
    public function tokenFor(Authenticatable $user, array $claims = []): string
    {
        return $this->issuer->issue($user, $claims);
    }

    public function collection(string $name): Builder
    {
        if (! preg_match('/^[a-z_][a-z0-9_]*$/', $name)) {
            throw new InvalidArgumentException("Invalid collection name [{$name}].");
        }

        return new Builder($this, $name);
    }

    /** Calls a custom endpoint, e.g. `Majan::endpoint('POST', '/orders/42/check', ['phone' => '0551234567'])`. */
    public function endpoint(string $method, string $path, array $data = []): array
    {
        $path = '/x/'.ltrim($path, '/');

        return strtoupper($method) === 'GET'
            ? $this->send('GET', $path, $data)
            : $this->send(strtoupper($method), $path, [], $data);
    }

    /**
     * Runs a GraphQL query or mutation and returns its `data`. Any error in the
     * response throws an MajanException with the status of the first error.
     */
    public function graphql(string $query, array $variables = [], ?string $operationName = null): array
    {
        $body = ['query' => $query, 'variables' => $variables ?: null, 'operationName' => $operationName];
        $json = $this->send('POST', '/graphql', [], array_filter($body, fn ($v) => $v !== null));
        if (! empty($json['errors'])) {
            $first = $json['errors'][0];
            throw new MajanException($first['message'] ?? 'GraphQL error', (int) ($first['extensions']['status'] ?? 400), $json);
        }

        return $json['data'] ?? [];
    }

    /** Triggers a webhook flow, signed with its secret from `majan.webhooks.{flow}`. */
    public function trigger(string $flow, array $payload = []): array
    {
        $secret = $this->config['webhooks'][$flow] ?? null;
        $body = json_encode($payload, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
        $request = $this->http()->withBody($body, 'application/json');
        if ($secret) {
            $request = $request->withHeaders(['X-Majan-Signature' => hash_hmac('sha256', $body, $secret)]);
        }

        return $this->decode($request->post('/flows/hooks/'.rawurlencode($flow)));
    }

    /** @internal Used by the query builder. */
    public function send(string $method, string $path, array $query = [], ?array $body = null): array
    {
        $request = $this->http();
        $response = match ($method) {
            'GET' => $request->get($path, $query),
            'DELETE' => $request->delete($path.($query ? '?'.http_build_query($query) : '')),
            default => $request->send($method, $path, ['query' => $query, 'json' => $body ?? []]),
        };

        return $this->decode($response);
    }

    private function http(): PendingRequest
    {
        $request = Http::baseUrl(rtrim($this->config['url'], '/').'/api/v1')
            ->acceptJson()
            ->timeout((int) ($this->config['timeout'] ?? 15))
            ->retry((int) ($this->config['retries'] ?? 2), 200, fn ($e) => $e instanceof \Illuminate\Http\Client\ConnectionException, throw: false);

        if ($this->token) {
            return $request->withToken($this->token);
        }
        if (! empty($this->config['api_key'])) {
            return $request->withHeaders(['X-Api-Key' => $this->config['api_key']]);
        }

        return $request;
    }

    private function decode(Response $response): array
    {
        if ($response->status() === 204) {
            return [];
        }
        $json = $response->json() ?? [];
        if ($response->failed()) {
            throw new MajanException($json['message'] ?? $response->reason(), $response->status(), is_array($json) ? $json : []);
        }

        return is_array($json) ? $json : ['data' => $json];
    }
}
