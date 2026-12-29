use std::{fs::File, io::Read, path::Path};

pub const DEFAULT: &str = "local-default";

// Only a genuinely missing file uses Rift's built-in defaults. An unreadable
// file, a link, or a future schema must not turn into implicit permission.
fn read(path: &Path) -> Result<Option<toml::Table>, ()> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(metadata) if metadata.is_file() && metadata.len() <= LIMIT => {}
        _ => return Err(()),
    }
    let mut raw = String::new();
    File::open(path)
        .map_err(|_| ())?
        .take(LIMIT + 1)
        .read_to_string(&mut raw)
        .map_err(|_| ())?;
    if raw.len() as u64 > LIMIT {
        return Err(());
    }
    let table = toml::from_str::<toml::Table>(&raw).map_err(|_| ())?;
    if table
        .get("version")
        .is_some_and(|v| v.as_integer() != Some(1))
    {
        return Err(());
    }
    Ok(Some(table))
}

#[cfg(target_os = "macos")]
pub fn control_disabled(file: &Path) -> bool {
    match read(file) {
        Ok(None) => true,
        Ok(Some(settings)) => settings
            .get("terminal_control")
            .is_none_or(|v| v.as_str() == Some("disabled")),
        Err(()) => false,
    }
}

// The ID is mutable. Confirm that it still denotes an unmodified local
// terminal. Never activate an SSH target or a user-supplied startup command
// simply because it reused the starter ID.
pub fn has_starter(file: &Path) -> bool {
    let table = match read(file) {
        Ok(Some(table)) => table,
        // Rift creates a starter store in memory when there's no file.
        Ok(None) => return true,
        Err(()) => return false,
    };
    let Some(entries) = table.get("profiles").and_then(toml::Value::as_array) else {
        return false;
    };
    let mut matches = entries
        .iter()
        .filter(|p| p.get("id").and_then(toml::Value::as_str) == Some(DEFAULT));
    let Some(config) = matches
        .next()
        .and_then(|p| p.get("config"))
        .and_then(toml::Value::as_table)
    else {
        return false;
    };
    if matches.next().is_some()
        || config.get("protocol").and_then(toml::Value::as_str) != Some("local_terminal")
    {
        return false;
    }
    // The macOS starter can be persisted with an explicit system Zsh.
    // Allow exactly that spelling, with no argv, environment or directory.
    config.len() == 1
        || (cfg!(target_os = "macos")
            && config.len() == 2
            && config.get("shell").and_then(toml::Value::as_str) == Some("/bin/zsh"))
}

#[test]
fn default_only_when_local_and_unmodified() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("connections.toml");
    assert!(has_starter(&file));
    let local = "[[profiles]]\nid='local-default'\nname='本机'\n[profiles.config]\nprotocol='local_terminal'\n";
    std::fs::write(&file, local).unwrap();
    assert!(has_starter(&file));
    std::fs::write(&file, format!("{local}shell='/bin/zsh'")).unwrap();
    assert_eq!(has_starter(&file), cfg!(target_os = "macos"));
    for invalid in [
        String::new(),
        local.replace("local-default", "other"),
        local.replace("local_terminal", "ssh"),
        format!("{local}args=['-c','anything']"),
        format!("{local}shell='/bin/zsh'\nargs=['-c','anything']"),
        format!("{local}env={{PATH='/tmp'}}"),
        format!("{local}working_dir='/tmp'"),
        format!("version=2\n{local}"),
        format!("{local}shell='custom.exe'"),
        format!("{local}{local}"),
        "not toml".to_string(),
    ] {
        std::fs::write(&file, invalid).unwrap();
        assert!(!has_starter(&file));
    }
}
