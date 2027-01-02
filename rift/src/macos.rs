use anyhow::{Context, Result, ensure};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSString, NSURL};
use std::{
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const BUNDLE_ID: &str = "io.ayasukaran.rtermx.local";
const EXECUTABLE: &str = "Contents/MacOS/rift";
const MANUAL: &str = "已请求打开 Rift。请点击「＋ → 本机终端」，或在 Rift 的「终端设置 → 本机终端控制」中允许读写后重试。";

fn installed(path: &Path) -> bool {
    if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "app") {
        return false;
    }
    let Some(bundle) =
        NSURL::from_directory_path(path).and_then(|url| NSBundle::bundleWithURL(&url))
    else {
        return false;
    };
    let exe = path.join(EXECUTABLE);
    bundle
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == BUNDLE_ID)
        && bundle
            .executableURL()
            .and_then(|url| url.to_file_path())
            .as_ref()
            == Some(&exe)
        && exe
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn find() -> Option<PathBuf> {
    autoreleasepool(|_| {
        if let Some(path) = std::env::var_os("REMOTE_RIFT_PATH").map(PathBuf::from) {
            return installed(&path).then_some(path);
        }
        let registered = NSWorkspace::sharedWorkspace()
            .URLForApplicationWithBundleIdentifier(&NSString::from_str(BUNDLE_ID))
            .and_then(|url| url.to_file_path());
        let user = std::env::home_dir().map(|home| home.join("Applications"));
        [
            registered,
            user.as_ref().map(|dir| dir.join("ROpenSource/Rift.app")),
            user.map(|dir| dir.join("Rift.app")),
            Some(PathBuf::from("/Applications/ROpenSource/Rift.app")),
            Some(PathBuf::from("/Applications/Rift.app")),
        ]
        .into_iter()
        .flatten()
        .find(|path| installed(path))
    })
}

fn running() -> bool {
    autoreleasepool(|_| {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
            BUNDLE_ID,
        ))
        .is_empty()
    })
}

fn starter_launch(app: &Path, config: &Path, is_running: bool) -> Option<Command> {
    if is_running
        || config.join("run/ctl.sock").symlink_metadata().is_ok()
        || !crate::profile::control_disabled(&config.join("settings.toml"))
        || !crate::profile::has_starter(&config.join("connections.toml"))
    {
        return None;
    }
    // Launch Services reuses an instance if another launch won the race.
    // Never force a new instance or send a second request to the socket.
    let mut request = Command::new("/usr/bin/open");
    request
        .arg("-a")
        .arg(app)
        .args(["--args", "--profile", crate::profile::DEFAULT])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Some(request)
}

pub fn launch(app: &Path, allowed: impl Fn() -> bool) -> Result<String> {
    let config = crate::config_dir();
    let explicit = std::env::var_os("RIFT_CONTROL_DIR")
        .or_else(|| std::env::var_os("RTERMX_CONTROL_DIR"))
        .map(PathBuf::from);
    if explicit.is_none()
        && let Some(dir) = &config
        && let Some(mut request) = starter_launch(app, dir, running())
    {
        ensure!(allowed(), "Rift 授权已结束");
        let status = request.status().context("无法调用系统打开 Rift")?;
        ensure!(status.success(), "无法启动目标设备上的 Rift");
        return Ok("已请求 Rift 打开本机终端，可在远程画面中确认。".into());
    }
    ensure!(allowed(), "Rift 授权已结束");
    let activated = autoreleasepool(|_| {
        NSURL::from_directory_path(app)
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
    });
    ensure!(activated, "无法启动目标设备上的 Rift");

    let Some(dir) = explicit
        .or_else(|| config.map(|dir| dir.join("run")))
        .filter(|dir| dir.is_absolute())
    else {
        return Ok(MANUAL.into());
    };
    // Give a cold launch time to bind. Poll the socket, never retry 'new'.
    let socket = dir.join("ctl.sock");
    let until = Instant::now() + Duration::from_secs(2);
    while !socket
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        ensure!(allowed(), "Rift 授权已结束");
        if Instant::now() >= until {
            return Ok(MANUAL.into());
        }
        thread::sleep(Duration::from_millis(80));
    }
    ensure!(allowed(), "Rift 授权已结束");
    create(&app.join(EXECUTABLE), &dir)
}

fn create(executable: &Path, dir: &Path) -> Result<String> {
    // The bundled CLI checks that the IPC directory is private to this uid.
    // Do not enumerate existing sessions or expose their titles/output.
    let mut child = Command::new(executable)
        .args(["ctl", "new"])
        .env_remove("RIFT_ASKPASS_SOCKET")
        .env("RIFT_CONTROL_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("无法调用 Rift 本机控制")?;
    let until = Instant::now() + Duration::from_secs(9);
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Rift 未及时响应，请先核对远程画面中的标签页");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        if error.contains("只读") || error.contains("未开启") || error.contains("无法连接 Rift")
        {
            return Ok(MANUAL.into());
        }
        if error.contains("对话框") {
            anyhow::bail!("请先完成 Rift 的当前对话框");
        }
        anyhow::bail!("Rift 未确认创建终端，请先检查目标设备上的 Rift 窗口和本机控制权限");
    }
    let pid = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>();
    ensure!(
        pid.is_ok_and(|id| id != 0),
        "未收到有效的 Rift 终端编号，请先检查目标设备上的标签页"
    );
    Ok("已在目标设备的 Rift 中新建本机终端。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;

    #[test]
    fn rejects_unrelated_app() {
        autoreleasepool(|_| {
            assert!(!installed(Path::new("/System/Applications/Calculator.app")));
            assert!(!installed(Path::new("Rift.app")));
        });
    }

    #[test]
    fn cold_launch_keeps_one_fixed_request_and_skips_running_or_controlled_hosts() {
        let app = Path::new("/Applications/Test Folder/Rift.app");
        let config = tempfile::tempdir().unwrap();
        let dir = config.path();
        let cold = || starter_launch(app, dir, false);
        let cmd = cold().unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/open");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "-a",
                "/Applications/Test Folder/Rift.app",
                "--args",
                "--profile",
                "local-default"
            ]
        );
        assert!(starter_launch(app, dir, true).is_none());
        let settings = dir.join("settings.toml");
        for mode in ["read_only", "read_write", "unknown"] {
            std::fs::write(&settings, format!("terminal_control='{mode}'")).unwrap();
            assert!(cold().is_none());
        }
        std::fs::write(&settings, "terminal_control='disabled'").unwrap();
        let connections = dir.join("connections.toml");
        let starter = "version=1\n[[profiles]]\nid='local-default'\nname='本机'\n[profiles.config]\nprotocol='local_terminal'\nshell='/bin/zsh'\n";
        std::fs::write(&connections, format!("{starter}args=['extra']")).unwrap();
        assert!(cold().is_none());
        std::fs::write(&connections, starter).unwrap();
        assert!(cold().is_some());
        std::fs::create_dir(dir.join("run")).unwrap();
        let _listener = UnixListener::bind(dir.join("run/ctl.sock")).unwrap();
        assert!(cold().is_none());
    }

    #[test]
    #[ignore = "Set REMOTE_TEST_RIFT_APP to a trusted Rift.app to test its CLI with isolated fake IPC"]
    fn real_cli_against_private_test_socket() {
        let app = PathBuf::from(std::env::var_os("REMOTE_TEST_RIFT_APP").unwrap());
        assert!(autoreleasepool(|_| installed(&app)));
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(dir.path().join("ctl.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        for (response, expected) in [
            ("\x0042\n", Some("已在目标设备")),
            ("\x01当前为只读模式，无法输入或创建会话", Some("请点击")),
            ("\x01请先完成当前对话框", None),
            ("\x000\n", None),
            ("\x00invalid", None),
        ] {
            let result = thread::scope(|scope| {
                scope.spawn(|| {
                    let until = Instant::now() + Duration::from_secs(5);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e)
                                if e.kind() == std::io::ErrorKind::WouldBlock
                                    && Instant::now() < until =>
                            {
                                thread::sleep(Duration::from_millis(10))
                            }
                            Err(e) => panic!("Rift CLI connection failed: {e}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut header = [0u8; 4];
                    stream.read_exact(&mut header).unwrap();
                    let expected = br#"{"New":null}"#;
                    assert_eq!(u32::from_be_bytes(header) as usize, expected.len());
                    let mut request = [0u8; 12];
                    stream.read_exact(&mut request).unwrap();
                    assert_eq!(&request, expected);
                    stream.write_all(response.as_bytes()).unwrap();
                });
                create(&app.join(EXECUTABLE), dir.path())
            });
            match expected {
                Some(text) => assert!(result.unwrap().contains(text)),
                None => assert!(result.is_err()),
            }
        }
    }
}
