<?php

namespace Majan\Laravel\Tests;

use Majan\Laravel\MajanServiceProvider;
use Orchestra\Testbench\TestCase as Orchestra;

abstract class TestCase extends Orchestra
{
    protected function getPackageProviders($app): array
    {
        return [MajanServiceProvider::class];
    }

    protected function defineEnvironment($app): void
    {
        $app['config']->set('majan.url', getenv('MAJAN_URL') ?: 'http://majan.test');
        $app['config']->set('majan.jwt.issuer', 'https://shop.test');
        $app['config']->set('majan.jwt.audience', 'majan');
        $app['config']->set('majan.jwt.secret', getenv('MAJAN_JWT_SECRET') ?: str_repeat('s', 40));
        $app['config']->set('majan.retries', 0);
    }
}
