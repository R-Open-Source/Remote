//! Host-local Rift integration. The wire operation has no arguments.
//! Call only for a live session with explicit control and Rift permission.

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod desktop;
#[cfg(windows)]
#[path = "windows.rs"]
mod desktop;
#[cfg(any(windows, target_os = "macos", test))]
mod profile;

#[cfg(any(windows, target_os = "macos"))]
fn config_dir() -> Option<std::path::PathBuf> {
    // Match Rift's upgrade behavior. A missing current directory can mean
    // that this account still uses its original rtermx directory in place.
    let resolve = |name| {
        directories::ProjectDirs::from("io", "AyasukaRan", name)
            .map(|dirs| dirs.config_dir().to_owned())
    };
    let current = resolve("rift")?;
    let previous = resolve("rtermx")?;
    Some(if !current.exists() && previous.is_dir() {
        previous
    } else {
        current
    })
}

/// Installation capability, not confirmation that local IPC is enabled.
pub fn available() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        desktop::find().is_some()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

/// Recheck the target on every request. Never take a path, profile,
/// command, working directory or keystrokes from the viewer.
pub fn open() -> anyhow::Result<String> {
    open_if(|| true)
}

/// Revalidate after cold startup, just before requesting a new tab. A
/// session that ends while the host is launching must not queue new input.
pub fn open_if(allowed: impl Fn() -> bool) -> anyhow::Result<String> {
    anyhow::ensure!(allowed(), "Rift 授权已结束");
    #[cfg(any(windows, target_os = "macos"))]
    {
        let app = desktop::find().ok_or_else(|| anyhow::anyhow!("目标设备未找到 Rift"))?;
        desktop::launch(&app, allowed)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    anyhow::bail!("此设备没有可用的 Rift 桌面终端")
}

#[test]
fn revoked_before_lookup() {
    assert_eq!(
        open_if(|| false).unwrap_err().to_string(),
        "Rift 授权已结束"
    );
}
