import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { adminApi, api } from '@/lib/api'
import type { FileItem, ListResponse } from '@/lib/types'

import { RESUMABLE_FROM, resumableUpload } from './resumable'

export interface FileFilters {
  search?: string
  kind?: string
  folder?: string
  limit?: number
  offset?: number
}

export function useFiles(f: FileFilters) {
  return useQuery({
    queryKey: ['files', f],
    queryFn: () => api.get<ListResponse<FileItem>>('/admin/files', { ...f }),
  })
}

/** One file with a fresh URL (signed URLs expire, so this is refetched when stale). */
export function useFile(id: number | null | undefined) {
  return useQuery({
    queryKey: ['file', id],
    queryFn: () => api.get<{ data: FileItem }>(`/admin/files/${id}`).then((r) => r.data),
    enabled: !!id,
    staleTime: 60_000,
  })
}

/** Uploads files one by one; large ones resume after a cut connection. `progress` is 0–100 while a large file is sending. */
export function useUpload() {
  const qc = useQueryClient()
  const [progress, setProgress] = useState<number | null>(null)
  const mutation = useMutation({
    mutationFn: async ({ files, folder }: { files: File[]; folder?: string }) => {
      const out: FileItem[] = []
      try {
        for (const file of files) {
          if (file.size >= RESUMABLE_FROM && adminApi()) {
            out.push(await resumableUpload(file, folder ?? '', (sent, total) => setProgress(Math.floor((sent / total) * 100))))
            setProgress(null)
            continue
          }
          const form = new FormData()
          form.append('file', file)
          if (folder) form.append('folder', folder)
          out.push((await api.upload<{ data: FileItem }>('/admin/files', form)).data)
        }
      } finally {
        setProgress(null)
      }
      return out
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ['files'] }),
  })
  return Object.assign(mutation, { progress })
}

export const isImage = (f: Pick<FileItem, 'content_type'>) => f.content_type.startsWith('image/')

export interface AssetOptions {
  width?: number
  height?: number
  fit?: 'cover' | 'contain'
  format?: 'jpeg' | 'png' | 'webp'
  quality?: number
}

/** URL of a resized copy, or the original URL when the file has no variants (SVG, non-images). */
export function assetUrl(f: Pick<FileItem, 'asset' | 'url'>, opts: AssetOptions): string {
  if (!f.asset) return f.url
  const url = new URL(f.asset, window.location.origin)
  for (const [k, v] of Object.entries(opts)) if (v !== undefined) url.searchParams.set(k, String(v))
  return url.pathname + url.search
}
