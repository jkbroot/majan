// Compile-time checks of the generic client (`tsc -p test`, no output).
// Interfaces as `majan types:generate` writes them.
import { createClient, type ItemsApi, type ListResult } from '../dist/index.js'

export interface Author {
  id: number
  name: string
  created_at: string
  updated_at: string
}

export interface Post {
  id: number
  title: string | { [locale: string]: string | null }
  author: number | Author | null
  tags?: number[] | Tag[]
  created_at: string
  updated_at: string
}

export interface Tag {
  id: number
  label: string
  created_at: string
  updated_at: string
}

export interface Schema {
  authors: Author
  posts: Post
  tags: Tag
}

type Equal<A, B> = (<X>() => X extends A ? 1 : 2) extends <X>() => X extends B ? 1 : 2 ? true : false
const expect = <T extends true>(_: T) => {}

const typed = createClient<Schema>({ url: 'http://majan.test' })
const postsApi: ItemsApi<Post> = typed.items('posts')
void postsApi

export async function typedCalls() {
  const posts = await typed.items('posts').list()
  expect<Equal<typeof posts, ListResult<Post>>>(true)
  const tag = await typed.items('tags').get(1)
  expect<Equal<typeof tag, Tag>>(true)
  await typed.items('posts').create({ title: 'Hello', author: 1 })
  // @ts-expect-error not a collection of the schema
  typed.items('nope')
  // @ts-expect-error not a field of Post
  await typed.items('posts').create({ nope: 1 })
  // @ts-expect-error wrong type for a field
  await typed.items('posts').update(1, { author: 'x' })
  // An explicit item type still works for a known collection.
  const custom = await typed.items<{ id: number }>('posts').get(1)
  expect<Equal<typeof custom, { id: number }>>(true)
}

// Without a schema, nothing changes: any name, items as records or as given.
const plain = createClient({ url: 'http://majan.test' })
export async function plainCalls() {
  const any = await plain.items('anything').get(1)
  expect<Equal<typeof any, Record<string, unknown>>>(true)
  const post = await plain.items<Post>('posts').get(1)
  expect<Equal<typeof post, Post>>(true)
  await plain.items<Post>('posts').update(1, { title: 'x' })
}
