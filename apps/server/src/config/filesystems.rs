//! Storage disks come from the install profile (`[storage]` in majan.toml), so
//! adding an S3 / R2 / Wasabi disk is configuration, not code.
use majan_core::storage::{DiskDriver, StorageConfig, Visibility};
use laravel::config::filesystems::{Filesystems, LocalDisk, S3Disk};
use laravel::config::{self, Env};

use crate::services::profile;

#[config::section]
fn filesystems(env: &Env) -> Filesystems {
    let mut filesystems = Filesystems::from_env(env);
    let storage = profile::load().map(|p| p.storage.clone()).unwrap_or_else(|_| StorageConfig::default_local());
    for disk in storage.disks.values() {
        match &disk.driver {
            DiskDriver::Local { root, mount } => {
                let mut local = LocalDisk::new(root.clone());
                if let Some(m) = mount {
                    local = local.mount(m.clone());
                }
                if disk.visibility == Visibility::Public {
                    local = local.public();
                }
                filesystems.add_disk(disk.name.clone(), local);
            }
            DiskDriver::S3 { bucket, access_key_env, secret_key_env, .. } => {
                // Validated by InstallProfile::validate at boot.
                let Ok(Some(ep)) = disk.s3_endpoint() else { continue };
                let mut s3 = S3Disk::new(bucket.clone(), ep.region.clone()).credentials(
                    env.get::<String>(access_key_env).unwrap_or_default(),
                    env.get::<String>(secret_key_env).unwrap_or_default(),
                );
                if let Some(e) = ep.endpoint {
                    s3 = s3.endpoint(e);
                }
                if ep.path_style {
                    s3 = s3.path_style();
                }
                if let Some(url) = &disk.public_url {
                    s3 = s3.public_url(url.clone());
                }
                filesystems.add_disk(disk.name.clone(), s3);
            }
        }
    }
    filesystems
}
