<?php

return [
    // Base URL of your Majan server, without /api/v1.
    'url' => env('MAJAN_URL', 'http://localhost:8080'),

    // Server-to-server API key (created in Majan: Custom APIs > API keys).
    // Used when no user is acting.
    'api_key' => env('MAJAN_API_KEY'),

    // Sign your users in to Majan with tokens issued here.
    // Majan must be configured with the same issuer, audience and secret ([external_jwt] in majan.toml).
    'jwt' => [
        'issuer' => env('MAJAN_JWT_ISSUER', env('APP_URL')),
        'audience' => env('MAJAN_JWT_AUDIENCE', 'majan'),
        'secret' => env('MAJAN_JWT_SECRET'),
        'ttl' => (int) env('MAJAN_JWT_TTL', 900),
        // Optional: map a user to an Majan app role (must be in allowed_roles on the Majan side).
        'role' => null, // fn (\Illuminate\Contracts\Auth\Authenticatable $user): ?string => ...
    ],

    // Secrets of webhook-triggered flows, keyed by flow key, for Majan::trigger().
    'webhooks' => [
        // 'new_order' => env('MAJAN_WEBHOOK_NEW_ORDER'),
    ],

    'timeout' => 15,
    'retries' => 2,
];
