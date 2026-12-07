use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Resend {
    #[env("RESEND_API_KEY")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Aws {
    #[env("AWS_ACCESS_KEY_ID")]
    pub key: Option<String>,
    #[env("AWS_SECRET_ACCESS_KEY")]
    pub secret: Option<String>,
    #[env("AWS_DEFAULT_REGION", default = "us-east-1")]
    pub region: String,
}
