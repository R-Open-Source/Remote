//! Reign trust is local to this installation. Only a native shell chooses the
//! private data directory. Neither account credentials nor decoded destinations
//! are written here. The iOS app and its extension share the same checkpoints.
use anyhow::{Context, Result, ensure};
use reign_client::{
    DeviceLink, DirectoryCheckpoint, DirectoryOptions, NativeClient, ServerLink, TrustedServer,
    device_public_key,
    route::{
        self,
        address::{AddressKind, VersionMark, generate_device_key, parse_address},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Default)]
pub(super) struct Store(pub Option<PathBuf>);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    direct: Option<TrustedServer>,
    device: Option<Device>,
    last: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    public: String,
    secret: [u8; 32],
    binding: Option<Binding>,
}

impl Drop for Device {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    pin: String,
    offer: String,
    mark: VersionMark,
}

struct Checkpoint {
    store: Store,
    public: String,
    pin: String,
    offer: String,
}

impl Checkpoint {
    fn commit(&self, mark: VersionMark, initial: bool) -> Result<()> {
        self.store.update(|state| self.apply(state, mark, initial))
    }
    fn apply(&self, state: &mut Settings, mark: VersionMark, initial: bool) -> Result<bool> {
        let device = state.device.as_mut().context("设备密钥不存在")?;
        ensure!(device.public == self.public, "设备密钥已更改");
        let target = format!("route://id/{}", mark.id);
        let next = Binding {
            pin: self.pin.clone(),
            offer: self.offer.clone(),
            mark,
        };
        if let Some(old) = &device.binding {
            ensure!(
                old.pin == next.pin && old.mark.id == next.mark.id,
                "请先解除旧的设备配对"
            );
            ensure!(
                next.mark.version > old.mark.version || next.mark == old.mark,
                "目录版本过旧或发生冲突"
            );
            if !initial {
                ensure!(old.offer == self.offer, "配对配置已更改");
            }
            if *old == next && (!initial || state.last == target) {
                return Ok(false);
            }
        } else {
            ensure!(initial, "设备未配对");
        }
        device.binding = Some(next);
        if initial {
            state.last = target;
        }
        Ok(true)
    }
}

#[route::async_trait]
impl DirectoryCheckpoint for Checkpoint {
    async fn save(&self, mark: VersionMark) -> Result<()> {
        // Re-read inside the lock: another process may already have advanced
        // this ID. A failed durable write must prevent Route authentication.
        self.commit(mark, false)
    }
}

fn read_state<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        other => other?,
    };
    ensure!(
        meta.is_file() && meta.len() <= 64 * 1024,
        "无效的本机配对记录"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(meta.permissions().mode() & 0o077 == 0, "配对记录权限过宽");
    }
    let mut bytes = Zeroizing::new(Vec::new());
    File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "配对记录过大");
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("本机配对记录损坏"))
}

impl Store {
    fn folder(&self) -> Result<&Path> {
        let root = self.0.as_deref().context("无法使用本机配对存储")?;
        ensure!(root.is_absolute(), "无效的配对目录");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(root)?;
        let meta = fs::symlink_metadata(root)?;
        ensure!(meta.is_dir(), "无效的配对目录");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(meta.permissions().mode() & 0o077 == 0, "配对目录权限过宽");
        }
        Ok(root)
    }

    fn read(&self) -> Result<Settings> {
        read_state(&self.folder()?.join("trust.json"))
    }

    // Lock a stable inode while atomically replacing the whole record. A crash
    // cannot separate a device secret, its public ID and the version mark.
    pub(super) fn lock(&self) -> Result<File> {
        let root = self.folder()?;
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(root.join(".lock"))?;
        lock.try_lock()
            .context("本机配对设置正在更新，请稍后重试")?;
        Ok(lock)
    }

    fn update(&self, edit: impl FnOnce(&mut Settings) -> Result<bool>) -> Result<()> {
        let lock = self.lock()?;
        let mut state = self.read()?;
        if edit(&mut state)? {
            self.persist("trust.json", &state, &lock)?;
        }
        Ok(())
    }

    fn persist(&self, file: &str, state: &impl Serialize, _lock: &File) -> Result<()> {
        let root = self.folder()?;
        let path = root.join(file);
        let mut out = tempfile::NamedTempFile::new_in(root)?;
        let bytes = Zeroizing::new(serde_json::to_vec(state)?);
        ensure!(bytes.len() <= 65536, "配对记录过大");
        out.write_all(&bytes)?;
        out.as_file().sync_all()?;
        out.persist(path)?;
        #[cfg(unix)]
        File::open(root)?.sync_all()?;
        Ok(())
    }

    /// A separate record keeps older Remote clients able to read trust.json.
    /// Never send the installation seed or a pairing private key to Reign.
    pub fn identity(&self, rename: Option<&str>) -> Result<([u8; 32], String)> {
        #[derive(Serialize, Deserialize)]
        struct Identity {
            seed: [u8; 32],
            name: String,
        }
        let lock = self.lock()?;
        let file = "device.json";
        let saved: Option<Identity> = read_state(&self.folder()?.join(file))?;
        let create = saved.is_none();
        let mut identity = saved.unwrap_or_else(|| Identity {
            seed: rand::random(),
            name: String::new(),
        });
        if let Some(name) = rename {
            identity.name = name.to_owned();
        }
        if create || rename.is_some() {
            self.persist(file, &identity, &lock)?;
        }
        Ok((identity.seed, identity.name))
    }

    pub fn summary(&self) -> Result<(String, String, String)> {
        if self.0.is_none() {
            return Ok(Default::default());
        }
        let s = self.read()?;
        let binding = s.device.as_ref().and_then(|d| d.binding.as_ref());
        Ok((
            s.last,
            s.device
                .as_ref()
                .map(|d| d.public.clone())
                .unwrap_or_default(),
            binding
                .map(|b| format!("route://id/{}", b.mark.id))
                .unwrap_or_default(),
        ))
    }

    pub fn forget(&self) -> Result<()> {
        self.update(|s| {
            *s = Settings::default();
            Ok(true)
        })
    }

    pub async fn device_key(&self) -> Result<()> {
        if self.read()?.device.is_some() {
            return Ok(());
        }
        let generated = generate_device_key().await?;
        self.update(|s| {
            if s.device.is_some() {
                return Ok(false);
            }
            s.device = Some(Device {
                public: device_public_key(&generated.public),
                secret: generated.secret.as_slice().try_into()?,
                binding: None,
            });
            Ok(true)
        })
    }

    pub fn remember(&self, server: &TrustedServer) -> Result<()> {
        self.update(|s| {
            if let Some(prev) = &s.direct {
                ensure!(
                    prev.fingerprint() == server.fingerprint(),
                    "服务器指纹已更改，请重新配对"
                );
            }
            if s.last == server.address()
                && s.direct
                    .as_ref()
                    .is_some_and(|d| d.address() == server.address())
            {
                return Ok(false);
            }
            s.direct = Some(server.clone());
            s.last = server.address().to_owned();
            Ok(true)
        })
    }

    pub async fn server_link(&self, link: &ServerLink, id: &str) -> Result<NativeClient> {
        let saved = self.read()?.direct;
        NativeClient::from_server_link(link, id, saved.as_ref())
            .await
            .context("无法核验直连链接，请检查 Route 地址、指纹和本机信任记录")
    }

    pub async fn device_link(&self, link: &DeviceLink, id: &str) -> Result<NativeClient> {
        // This SDK operation unseals the offline offer locally. Keep the device
        // lock through verification and the atomic replacement of the checkpoint.
        let lock = self.lock()?;
        let mut state = self.read()?;
        let device = state
            .device
            .as_ref()
            .context("请先在设备配对中生成公钥，让管理员为本机签发专属码")?;
        let previous = if let Some(binding) = &device.binding {
            let offer: serde_json::Value =
                serde_json::from_str(&binding.offer).context("本机配对记录无效")?;
            ensure!(
                offer["format"] == 1 && offer.get("directory").is_none(),
                "当前设备已经绑定在线目录，不能改用离线专属码"
            );
            Some((binding.pin.as_str(), &binding.mark))
        } else {
            None
        };
        let (client, mark) = NativeClient::from_device_link(link, &device.secret, previous, id)
            .await
            .context("专属码与本机不匹配、已过期或版本过旧")?;
        let checkpoint = Checkpoint {
            store: self.clone(),
            public: device.public.clone(),
            pin: link.fingerprint().to_owned(),
            offer: link.pairing_file(),
        };
        if checkpoint.apply(&mut state, mark, true)? {
            self.persist("trust.json", &state, &lock)
                .context("保存配对版本失败，已停止连接")?;
        }
        Ok(client)
    }

    /// A new direct address must be explicitly verified before use. A saved
    /// server never falls back to discovery if its certificate changes.
    pub async fn known(&self, address: &str, id: &str) -> Result<Option<NativeClient>> {
        match parse_address(address).context("请输入 Route 服务器地址或已配对的永久 ID")?
        {
            AddressKind::Direct { .. } => {
                let trusted = self.read()?.direct.filter(|d| d.address() == address);
                if let Some(server) = trusted {
                    let client = NativeClient::new(server, id)?;
                    Ok(Some(client))
                } else {
                    Ok(None)
                }
            }
            AddressKind::Id { .. } => Ok(Some(self.pair(id, None, Some(address)).await?)),
            AddressKind::Encrypted => anyhow::bail!("请使用配对配置和永久 ID"),
        }
    }

    pub async fn pair(
        &self,
        id: &str,
        input: Option<(&str, &str)>,
        uri: Option<&str>,
    ) -> Result<NativeClient> {
        let device = self
            .read()?
            .device
            .context("请先生成设备公钥并导入配对配置")?;
        let previous = device.binding.as_ref();
        let (offer, pin) = match input {
            Some((offer, pin)) => (offer.to_owned(), pin.trim().to_ascii_lowercase()),
            None => {
                let saved = previous.context("请先导入管理员签发的配对配置")?;
                (saved.offer.clone(), saved.pin.clone())
            }
        };
        ensure!(
            offer.len() <= 16384 && valid_pin(&pin),
            "需要配对配置和完整的 64 位指纹"
        );
        if let Some(old) = previous {
            ensure!(old.pin == pin, "配对指纹已更改，请先核实原绑定");
        }
        let checkpoint = Arc::new(Checkpoint {
            store: self.clone(),
            public: device.public.clone(),
            pin,
            offer,
        });
        let options = DirectoryOptions {
            checkpoint: Some(checkpoint.clone()),
            ..Default::default()
        };
        let (client, mark) = NativeClient::paired_with_directory(
            checkpoint.offer.as_bytes(),
            &checkpoint.pin,
            &device.secret,
            previous.map(|b| &b.mark),
            id,
            uri,
            options,
        )
        .await
        .context("无法验证配对，请检查设备公钥、配置、指纹和目录状态")?;
        checkpoint
            .commit(mark, true)
            .context("保存配对版本失败，已停止连接")?;
        Ok(client)
    }
}

pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 64 && pin.bytes().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cannot_roll_back_or_rebind_a_directory_checkpoint() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store(Some(temp.path().join("pairing")));
        store.device_key().await.unwrap();
        let public = store.summary().unwrap().1;
        assert_eq!(public.len(), 43);
        store.device_key().await.unwrap();
        assert_eq!(store.summary().unwrap().1, public);
        let checkpoint = Checkpoint {
            store: store.clone(),
            public,
            pin: "a".repeat(64),
            offer: "opaque".into(),
        };
        let mut mark = VersionMark {
            id: "stable".into(),
            version: 3,
            digest: Some("x".into()),
        };
        checkpoint.commit(mark.clone(), true).unwrap();
        let mut updated = mark.clone();
        updated.version += 1;
        checkpoint.save(updated.clone()).await.unwrap();
        assert!(checkpoint.save(mark.clone()).await.is_err());
        mark.version = 4;
        mark.digest = Some("y".into());
        assert!(checkpoint.save(mark.clone()).await.is_err());
        mark.id = "unrelated".into();
        mark.version = 6;
        assert!(checkpoint.save(mark).await.is_err());
        let reloaded = store.read().unwrap();
        assert!(reloaded.device.unwrap().binding.as_ref().unwrap().mark == updated);
        store.forget().unwrap();
        assert!(checkpoint.save(updated).await.is_err());
        assert_eq!(store.summary().unwrap(), Default::default());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_insecure_storage() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("private");
        let store = Store(Some(path.clone()));
        store.forget().unwrap();
        let record = path.join("trust.json");
        fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.read().is_err());
        fs::remove_file(&record).unwrap();
        symlink(tmp.path().join("other"), &record).unwrap();
        assert!(store.forget().is_err());
    }
}
