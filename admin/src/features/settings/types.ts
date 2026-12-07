// Shapes of `/admin/settings`, and the flat values the form edits.

export interface UploadRule {
  folder: string
  disk: string
  visibility?: 'public' | 'private' | null
  max_bytes?: number | null
  allowed_types?: string[]
}

export interface ImagePreset {
  key: string
  width?: number | null
  height?: number | null
  fit?: 'cover' | 'contain' | null
  format?: 'jpeg' | 'png' | 'webp' | null
  quality?: number | null
}

export type TransformPolicy = 'all' | 'presets' | 'none'

interface Sections {
  general: { project_name: string; locales: string[]; default_locale: string }
  security: {
    admin_session_minutes: number
    app_session_minutes: number
    otp_signup: boolean
    default_country_code: string
    admin_password_min: number
    app_password_min: number
    mcp_oauth: boolean
    share_links: boolean
    oidc_provider: boolean
  }
  files: {
    default_disk: string
    max_upload_bytes: number
    signed_url_seconds: number
    upload_rules: UploadRule[]
    image_transforms: TransformPolicy
    image_presets: ImagePreset[]
  }
  backups: { at: string | null; keep: number; disk: string | null }
  retention: { activity_days: number; revision_days: number; flow_run_days: number }
  mail: { address: string | null; name: string | null }
  identity: {
    email_signup: boolean
    signup_role: string
    signup_domains: string[]
    email_code_login: boolean
    redirect_urls: string[]
  }
}

export interface SettingsData {
  settings: Record<string, unknown>
  effective: Sections
  defaults: Sections
  limits: {
    admin_session_minutes: [number, number]
    app_session_minutes: [number, number]
    admin_password_min: [number, number]
    app_password_min: [number, number]
    upload_bytes: [number, number]
    signed_url_seconds: [number, number]
    backup_keep: [number, number]
    retention_days: [number, number]
  }
  fixed: {
    tenancy: string
    tenant_resolution: string
    features: string[]
    disks: { name: string; driver: string; visibility: 'public' | 'private' }[]
    mailer: string
    sms_provider: string
    cors_origins: string[]
    api_rate_per_minute: number | null
    trusted_proxies: boolean
    backup_dir: string
  }
}

/** The keys `PUT /admin/settings` takes. */
export interface Values {
  project_name: string
  locales: string[]
  default_locale: string
  admin_session_minutes: number
  app_session_minutes: number
  otp_signup: boolean
  default_country_code: string
  admin_password_min: number
  app_password_min: number
  mcp_oauth: boolean
  share_links: boolean
  oidc_provider: boolean
  default_disk: string
  max_upload_bytes: number
  signed_url_seconds: number
  upload_rules: UploadRule[]
  image_transforms: TransformPolicy
  image_presets: ImagePreset[]
  backup_at: string
  backup_keep: number
  /** A private disk that receives a copy of each backup, or `off`. */
  backup_disk: string
  /** Days logs are kept; 0 keeps everything. */
  activity_days: number
  revision_days: number
  flow_run_days: number
  mail_from_address: string
  mail_from_name: string
  email_signup: boolean
  email_signup_role: string
  email_signup_domains: string[]
  email_code_login: boolean
  auth_redirect_urls: string[]
}

export function flatten(s: Sections): Values {
  return {
    ...s.general,
    ...s.security,
    ...s.files,
    backup_at: s.backups.at ?? 'off',
    backup_keep: s.backups.keep,
    backup_disk: s.backups.disk ?? 'off',
    ...s.retention,
    mail_from_address: s.mail.address ?? '',
    mail_from_name: s.mail.name ?? '',
    email_signup: s.identity.email_signup,
    email_signup_role: s.identity.signup_role,
    email_signup_domains: s.identity.signup_domains,
    email_code_login: s.identity.email_code_login,
    auth_redirect_urls: s.identity.redirect_urls,
  }
}

export interface SectionProps {
  data: SettingsData
  draft: Values
  defaults: Values
  set: (patch: Partial<Values>) => void
  dirty: boolean
}

export const MB = 1024 * 1024
