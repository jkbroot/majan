<?php

namespace Majan\Laravel;

use Majan\Laravel\Auth\TokenIssuer;
use Illuminate\Support\ServiceProvider;

class MajanServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->mergeConfigFrom(__DIR__.'/../config/majan.php', 'majan');

        $this->app->singleton(TokenIssuer::class, fn ($app) => new TokenIssuer($app['config']->get('majan.jwt')));
        $this->app->singleton(Majan::class, fn ($app) => new Majan($app['config']->get('majan'), $app->make(TokenIssuer::class)));
        $this->app->alias(Majan::class, 'majan');
    }

    public function boot(): void
    {
        if ($this->app->runningInConsole()) {
            $this->publishes([__DIR__.'/../config/majan.php' => config_path('majan.php')], 'majan-config');
        }
    }
}
