/**
 * Types for Majan panel extension sources (interfaces, layouts, modules).
 *
 * An extension source is a classic script that runs inside a sandboxed frame
 * after the Majan runtime. Its only way out is `window.majan`. Reference this
 * file from a plain JavaScript source to get editor types:
 *
 *     /// <reference types="@majan/plugin-sdk/panel" />
 */

export {}

declare global {
  /** The extension runtime, set up before the source runs. */
  var majan: Majan.Runtime

  interface Window {
    majan: Majan.Runtime
  }

  namespace Majan {
    type Kind = 'interface' | 'layout' | 'module'
    type Theme = 'light' | 'dark'
    type Locale = 'ar' | 'en'
    type Dir = 'rtl' | 'ltr'
    type Tone = 'info' | 'success' | 'error'
    type Method = 'GET' | 'POST' | 'PATCH' | 'DELETE'

    /** Field types an interface may declare (scalar, without `encrypted`). */
    type FieldType =
      | 'string'
      | 'text'
      | 'integer'
      | 'big_integer'
      | 'decimal'
      | 'boolean'
      | 'date'
      | 'date_time'
      | 'json'
      | 'uuid'

    interface BaseContext {
      kind: Kind
      /** Plugin id. */
      plugin: string
      /** Extension name inside the plugin. */
      name: string
      locale: Locale
      dir: Dir
      theme: Theme
    }

    interface InterfaceContext<V = unknown> extends BaseContext {
      kind: 'interface'
      collection: string
      field: { name: string; type: FieldType; options: Record<string, unknown> }
      value: V
      readonly: boolean
      /** The item being edited as the form currently holds it (may be unsaved), without encrypted fields. */
      item: Record<string, unknown>
    }

    interface LayoutQuery {
      filter?: Record<string, unknown> | null
      search?: string | null
      sort?: string[] | string | null
    }

    interface LayoutContext extends BaseContext {
      kind: 'layout'
      collection: string
      /** `meta.layout.options` of the collection. */
      options: Record<string, unknown>
      /** The list state the panel shows around the layout. */
      query: LayoutQuery
    }

    interface ModuleContext extends BaseContext {
      kind: 'module'
      /** The panel path after the module's own prefix. */
      path: string
    }

    type Context = InterfaceContext | LayoutContext | ModuleContext

    interface ThemeEvent {
      theme: Theme
      locale: Locale
      dir: Dir
    }

    interface RequestOptions {
      /**
       * Query parameters with plain values (text, number, boolean). Send
       * objects such as `filter` as text: `JSON.stringify(filter)`.
       */
      query?: Record<string, string | number | boolean | null | undefined>
      body?: unknown
    }

    interface Response<B = any> {
      /** HTTP status; 403 when the bridge allowlist refuses the call. */
      status: number
      body: B
    }

    interface Runtime {
      /** Calls back once the host sends the first context (at once if it already did). */
      ready(callback: (context: Context) => void): void
      /** The last context the host sent, or null before init. */
      readonly context: Context | null
      /** Interface: the host changed the value. */
      on(event: 'value', callback: (value: unknown) => void): void
      /** Theme, locale or direction changed. */
      on(event: 'theme', callback: (event: ThemeEvent) => void): void
      /** Interface only: sets the field value in the form. */
      setValue(value: unknown): void
      /**
       * Calls the API as the signed-in admin. `path` is relative to /api/v1.
       * Exact routes only (`{id}` is digits), for collections in the plugin's access:
       * GET `/admin/items/{c}`, `/admin/items/{c}/aggregate`, `/admin/items/{c}/{id}`,
       * `/admin/items/{c}/{id}/workflow`, `/admin/collections/{c}`;
       * POST `/admin/items/{c}`, `/admin/items/{c}/reorder`;
       * PATCH and DELETE `/admin/items/{c}`, `/admin/items/{c}/{id}`.
       * Writes take no query. Anything else answers 403.
       */
      request<B = any>(method: Method, path: string, options?: RequestOptions): Promise<Response<B>>
      /** Opens a panel path starting with /content/ or /x/. */
      navigate(path: string): void
      /** Shows a toast in the panel. */
      notify(text: string, tone?: Tone): void
      /** Sets the frame height in pixels (also done automatically). */
      resize(height: number): void
    }
  }
}
