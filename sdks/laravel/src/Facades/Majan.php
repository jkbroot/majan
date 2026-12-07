<?php

namespace Majan\Laravel\Facades;

use Illuminate\Support\Facades\Facade;

/**
 * @method static \Majan\Laravel\Query\Builder collection(string $name)
 * @method static \Majan\Laravel\Majan as(\Illuminate\Contracts\Auth\Authenticatable $user)
 * @method static \Majan\Laravel\Majan withToken(string $token)
 * @method static string tokenFor(\Illuminate\Contracts\Auth\Authenticatable $user, array $claims = [])
 * @method static array endpoint(string $method, string $path, array $data = [])
 * @method static array graphql(string $query, array $variables = [], ?string $operationName = null)
 * @method static array trigger(string $flow, array $payload = [])
 *
 * @see \Majan\Laravel\Majan
 */
class Majan extends Facade
{
    protected static function getFacadeAccessor(): string
    {
        return 'majan';
    }
}
