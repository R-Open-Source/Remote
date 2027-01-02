use crate::profile;
use std::{
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
};

fn executable(path: &Path) -> bool {
    // Avoid searching the current directory, PATH or a UNC share.
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("rift.exe"))
        && path.is_file()
}

pub fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("REMOTE_RIFT_PATH").map(PathBuf::from) {
        return executable(&path).then_some(path);
    }
    // Inno Setup stores the actual install location, including a non-default
    // path selected by the user. ZIP distributions can use the override.
    let registered = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\R-Open-Source.Rift_is1")
        .ok()
        .and_then(|key| key.get_string("InstallLocation").ok())
        .map(|dir| PathBuf::from(dir).join("rift.exe"));
    let programs = directories::BaseDirs::new().map(|dirs| dirs.data_local_dir().join("Programs"));
    let shared = programs
        .as_ref()
        .map(|dir| dir.join("ROpenSource/Rift/rift.exe"));
    let legacy = programs.map(|dir| dir.join("Rift/rift.exe"));
    [registered, shared, legacy]
        .into_iter()
        .flatten()
        .find(|path| executable(path))
}

pub fn launch(exe: &Path, allowed: impl Fn() -> bool) -> anyhow::Result<String> {
    let mut cmd = Command::new(exe);
    let can_open =
        crate::config_dir().is_some_and(|dir| profile::has_starter(&dir.join("connections.toml")));
    if can_open {
        cmd.args(["--profile", profile::DEFAULT]);
    }
    anyhow::ensure!(allowed(), "Rift 授权已结束");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| anyhow::anyhow!("无法启动目标设备上的 Rift"))?;
    // Windows Rift accepts --profile but provides no completion IPC.
    Ok(if can_open {
        "已请求 Rift 打开本机终端，可在远程画面中确认。"
    } else {
        "已请求启动 Rift。默认连接已变更或不可用，请点击「＋ → 本机终端」。"
    }
    .into())
}
