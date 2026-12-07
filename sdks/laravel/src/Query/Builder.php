<?php

namespace Majan\Laravel\Query;

use Majan\Laravel\Majan;
use Illuminate\Support\Collection;
use InvalidArgumentException;

/**
 * Fluent queries compiled to the Majan filter language:
 *
 *   Majan::collection('posts')
 *       ->where('status', 'published')
 *       ->where('price', '>', 10)
 *       ->whereHas('author', fn ($q) => $q->where('name', 'Sara'))
 *       ->with('author.name', 'tags.label')
 *       ->orderByDesc('created_at')
 *       ->limit(20)
 *       ->get();
 */
class Builder
{
    private const OPERATORS = [
        '=' => '_eq', '!=' => '_neq', '<>' => '_neq', '<' => '_lt', '<=' => '_lte', '>' => '_gt', '>=' => '_gte',
        'in' => '_in', 'not in' => '_nin', 'like' => '_contains', 'starts with' => '_starts_with',
    ];

    /** @var array<int, array> */
    private array $conditions = [];
    /** @var array<int, string> */
    private array $fields = [];
    /** @var array<int, string> */
    private array $sort = [];
    private ?int $limit = null;
    private ?int $offset = null;
    private ?string $search = null;
    private ?string $locale = null;

    public function __construct(private ?Majan $client, private string $collection) {}

    public function where(string $field, mixed $operator = null, mixed $value = null): static
    {
        if (func_num_args() === 2) {
            [$operator, $value] = ['=', $operator];
        }
        $op = self::OPERATORS[strtolower((string) $operator)] ?? throw new InvalidArgumentException("Unsupported operator [{$operator}].");
        $this->conditions[] = [$field => [$op => $value]];

        return $this;
    }

    public function whereIn(string $field, array $values): static
    {
        return $this->where($field, 'in', array_values($values));
    }

    public function whereNotIn(string $field, array $values): static
    {
        return $this->where($field, 'not in', array_values($values));
    }

    public function whereNull(string $field): static
    {
        $this->conditions[] = [$field => ['_null' => true]];

        return $this;
    }

    public function whereNotNull(string $field): static
    {
        $this->conditions[] = [$field => ['_nnull' => true]];

        return $this;
    }

    /** Groups conditions with OR: `->orWhere(fn ($q) => $q->where('a', 1)->where('b', 2))`. */
    public function orWhere(callable $group): static
    {
        $nested = new static(null, $this->collection);
        $group($nested);
        $this->conditions[] = ['_or' => $nested->conditions];

        return $this;
    }

    /** Related rows must match (`_some`), e.g. posts whose author is Sara. */
    public function whereHas(string $relation, callable $constraint): static
    {
        $nested = new static(null, $this->collection);
        $constraint($nested);
        $this->conditions[] = [$relation => ['_some' => $nested->compileFilter() ?? (object) []]];

        return $this;
    }

    /** No related row may match (`_none`). */
    public function whereDoesntHave(string $relation, callable $constraint): static
    {
        $nested = new static(null, $this->collection);
        $constraint($nested);
        $this->conditions[] = [$relation => ['_none' => $nested->compileFilter() ?? (object) []]];

        return $this;
    }

    public function select(string ...$fields): static
    {
        $this->fields = array_values(array_unique([...$this->fields, ...$fields]));

        return $this;
    }

    /** Adds related fields: `->with('author.name', 'tags.*')`. */
    public function with(string ...$paths): static
    {
        if (! $this->fields) {
            $this->fields = ['*'];
        }

        return $this->select(...$paths);
    }

    public function orderBy(string $field, string $direction = 'asc'): static
    {
        $this->sort[] = strtolower($direction) === 'desc' ? "-{$field}" : $field;

        return $this;
    }

    public function orderByDesc(string $field): static
    {
        return $this->orderBy($field, 'desc');
    }

    public function latest(string $field = 'created_at'): static
    {
        return $this->orderByDesc($field);
    }

    public function limit(int $limit): static
    {
        $this->limit = max(1, min($limit, 500));

        return $this;
    }

    public function offset(int $offset): static
    {
        $this->offset = max(0, $offset);

        return $this;
    }

    public function search(string $text): static
    {
        $this->search = $text;

        return $this;
    }

    /** Resolve translated fields in this locale (`*` = every translation). */
    public function locale(string $locale): static
    {
        $this->locale = $locale;

        return $this;
    }

    public function compileFilter(): ?array
    {
        return match (count($this->conditions)) {
            0 => null,
            1 => $this->conditions[0],
            default => ['_and' => $this->conditions],
        };
    }

    /** The query string sent to Majan. */
    public function toQuery(): array
    {
        $filter = $this->compileFilter();

        return array_filter([
            'fields' => $this->fields ? implode(',', $this->fields) : null,
            'filter' => $filter ? json_encode($filter, JSON_UNESCAPED_UNICODE) : null,
            'sort' => $this->sort ? implode(',', $this->sort) : null,
            'limit' => $this->limit,
            'offset' => $this->offset,
            'search' => $this->search,
            'locale' => $this->locale,
        ], fn ($v) => $v !== null);
    }

    public function get(): Collection
    {
        return collect($this->client()->send('GET', $this->path(), $this->toQuery())['data'] ?? []);
    }

    /** Rows plus the total count of matching rows. */
    public function paginate(int $perPage = 25, int $page = 1): array
    {
        $this->limit($perPage)->offset(($page - 1) * $perPage);
        $res = $this->client()->send('GET', $this->path(), $this->toQuery());

        return ['data' => collect($res['data'] ?? []), 'total' => $res['meta']['total'] ?? null, 'page' => $page, 'per_page' => $perPage];
    }

    public function first(): ?array
    {
        return $this->limit(1)->get()->first();
    }

    public function find(int $id): ?array
    {
        $query = array_intersect_key($this->toQuery(), array_flip(['fields', 'locale']));
        try {
            return $this->client()->send('GET', $this->path()."/{$id}", $query)['data'] ?? null;
        } catch (\Majan\Laravel\Exceptions\MajanException $e) {
            if ($e->status === 404) {
                return null;
            }
            throw $e;
        }
    }

    public function count(): int
    {
        return (int) ($this->client()->send('GET', $this->path(), ['fields' => 'id', 'limit' => 1] + $this->toQuery())['meta']['total'] ?? 0);
    }

    public function create(array $data): array
    {
        return $this->client()->send('POST', $this->path(), [], $data)['data'] ?? [];
    }

    public function update(int $id, array $data): array
    {
        return $this->client()->send('PATCH', $this->path()."/{$id}", [], $data)['data'] ?? [];
    }

    public function delete(int $id): void
    {
        $this->client()->send('DELETE', $this->path()."/{$id}");
    }

    private function path(): string
    {
        return '/items/'.$this->collection;
    }

    private function client(): Majan
    {
        return $this->client ?? throw new InvalidArgumentException('Nested query groups cannot be executed.');
    }
}
