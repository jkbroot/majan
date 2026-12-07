<?php

namespace Majan\Laravel\Exceptions;

use RuntimeException;

/** An error answered by Majan (validation, permission, not found…). */
class MajanException extends RuntimeException
{
    public function __construct(string $message, public readonly int $status, public readonly array $body = [])
    {
        parent::__construct($message, $status);
    }

    public function isValidation(): bool
    {
        return $this->status === 422;
    }

    public function isForbidden(): bool
    {
        return $this->status === 403;
    }
}
