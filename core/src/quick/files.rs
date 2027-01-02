//! Remote owns just one discovery document. Treat even our previous copy as
//! untrusted. The credential store, private pairing files and UI never cross
//! this boundary.
use super::{now, printable};
use crate::{Store, trust::valid_pin};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

#[cfg(windows)]
#[path = "windows.rs"]
mod windows;

const SOURCE: &str = "remote-desktop";
const FILE: &str = "remote-desktop.json";
const MAX_BYTES: u64 = 16 * 1024;
const MAX_OFFERS: usize = 8;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    client_id: String,
    offers: Vec<Offer>,
}

// No endpoint, device secret, token or login ticket belongs in this type.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Offer {
    pub offer_id: String,
    pub username: String,
    pub expires_at: u64,
    pub trusted_root: String,
}

impl Offer {
    pub fn valid(&self, time: u64) -> bool {
        printable(&self.username, 64)
            && self.offer_id.len() == 43
            && URL_SAFE_NO_PAD
                .decode(&self.offer_id)
                .is_ok_and(|raw| raw.len() == 32)
            && valid_pin(&self.trusted_root)
            && self.expires_at > time
            && self.expires_at <= time + 300
    }
}

#[cfg(unix)]
fn private(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o077 == 0
}

fn normal(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn folder(base: &Path, create: bool) -> Result<Option<PathBuf>> {
    ensure!(
        base.is_absolute()
            && !base.to_string_lossy().starts_with(r"\\")
            && !base.to_string_lossy().starts_with("//"),
        "invalid data directory"
    );
    let mut dir = base.to_path_buf();
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(meta.is_dir() && normal(&meta), "invalid data directory");
    for component in ["ROpenSource", "Reign", "quick-login", "v1"] {
        dir.push(component);
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            if let Err(err) = builder.create(&dir)
                && err.kind() != ErrorKind::AlreadyExists
            {
                return Err(err.into());
            }
        }
        let meta = match fs::symlink_metadata(&dir) {
            Err(e) if !create && e.kind() == ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        ensure!(meta.is_dir() && normal(&meta), "invalid directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o022 == 0,
                "untrusted directory"
            );
            if matches!(component, "quick-login" | "v1") {
                ensure!(private(&meta), "shared directory");
            }
        }
        #[cfg(windows)]
        if component == "v1" {
            windows::restrict(&dir, true)?;
        }
    }
    Ok(Some(dir))
}

fn load(path: &Path) -> Result<Document> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(Document {
                version: 1,
                client_id: SOURCE.into(),
                offers: vec![],
            });
        }
        other => other?,
    };
    ensure!(
        normal(&meta) && meta.is_file() && meta.len() <= MAX_BYTES,
        "invalid offer file"
    );
    let mut opts = File::options();
    opts.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && normal(&meta), "invalid file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(private(&meta) && meta.nlink() == 1, "untrusted file");
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES && bytes.first() == Some(&b'{'),
        "invalid file"
    );
    let doc: Document = serde_json::from_slice(&bytes)?;
    ensure!(
        doc.version == 1 && doc.client_id == SOURCE && doc.offers.len() <= MAX_OFFERS,
        "invalid source"
    );
    Ok(doc)
}

pub(super) struct Publisher {
    base: PathBuf,
    store: Store,
    owned: Option<String>,
}

impl Publisher {
    pub fn new(base: PathBuf, store: Store) -> Self {
        Self {
            base,
            store,
            owned: None,
        }
    }

    pub fn publish(&mut self, offer: Offer) -> Result<()> {
        let id = offer.offer_id.clone();
        self.update(Some(offer))?;
        self.owned = Some(id);
        Ok(())
    }

    pub fn remove(&mut self) -> Result<()> {
        if self.owned.is_some() {
            self.update(None)?;
            self.owned = None;
        }
        Ok(())
    }

    fn update(&self, new: Option<Offer>) -> Result<()> {
        // All windows share the same per-user private Remote folder and lock.
        let _guard = self.store.lock()?;
        let time = now();
        if let Some(o) = &new {
            ensure!(o.valid(time), "invalid discovery offer");
        }
        let Some(dir) = folder(&self.base, new.is_some())? else {
            return Ok(());
        };
        let path = dir.join(FILE);
        let mut doc = load(&path)?;
        doc.offers
            .retain(|o| o.valid(time) && Some(&o.offer_id) != self.owned.as_ref());
        if let Some(o) = new {
            ensure!(
                doc.offers.len() < MAX_OFFERS
                    && doc.offers.iter().all(|v| {
                        v.offer_id != o.offer_id
                            && (v.username != o.username
                                || !v.trusted_root.eq_ignore_ascii_case(&o.trusted_root))
                    }),
                "already published"
            );
            doc.offers.push(o);
        }
        if doc.offers.is_empty() {
            match fs::remove_file(&path) {
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                other => other?,
            }
        } else {
            let bytes = serde_json::to_vec(&doc)?;
            ensure!(bytes.len() as u64 <= MAX_BYTES, "document too large");
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            #[cfg(windows)]
            windows::restrict(tmp.path(), false)?;
            #[cfg(unix)]
            ensure!(private(&tmp.as_file().metadata()?), "untrusted file");
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)?;
        }
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}
