//! Install the tool by linking to the signed binary inside this app bundle.
use anyhow::{Context, ensure};
use std::{
    fs,
    io::ErrorKind,
    os::unix::{fs::PermissionsExt, fs::symlink},
    path::{Path, PathBuf},
};

pub(crate) fn install(app_executable: &Path, home: &Path) -> anyhow::Result<PathBuf> {
    let macos = app_executable
        .parent()
        .context("Gate executable has no parent directory")?;
    let contents = macos
        .parent()
        .context("Gate executable has no bundle contents directory")?;
    let bundle = contents
        .parent()
        .context("Gate executable has no app bundle")?;
    ensure!(
        app_executable.is_absolute()
            && macos.ends_with("MacOS")
            && contents.ends_with("Contents")
            && bundle.extension().is_some_and(|ext| ext == "app"),
        "Install the command-line tool from a bundled Hellas Gate app"
    );
    let cli = macos.join("hellas");
    let metadata = fs::symlink_metadata(&cli)
        .context("The app bundle is missing the Hellas command-line tool")?;
    ensure!(
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        "The bundled Hellas command-line tool is not executable"
    );
    ensure!(
        home.is_absolute(),
        "Gate could not determine your home directory"
    );
    let local = home.join(".local");
    let bin = local.join("bin");
    for dir in [&local, &bin] {
        match fs::create_dir(dir) {
            Ok(()) => (),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => ensure!(
                fs::symlink_metadata(dir)?.is_dir(),
                "{} must be a directory, not a symlink or file",
                dir.display()
            ),
            Err(error) => {
                return Err(error).with_context(|| format!("Cannot create {}", dir.display()));
            }
        }
    }
    let link = bin.join("hellas");
    match symlink(&cli, &link) {
        Ok(()) => (),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            ensure!(
                fs::read_link(&link).is_ok_and(|current| current == cli),
                "{} is already occupied. Move that command before installing Gate's tool",
                link.display()
            );
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Cannot install {}", link.display()));
        }
    }
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_bundle_tool_idempotently_and_preserves_conflicts() {
        let temporary = tempfile::tempdir().unwrap();
        let macos = temporary.path().join("Renamed Gate.app/Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        let app = macos.join("hellas-gate");
        let cli = macos.join("hellas");
        let home = temporary.path().join("home");
        fs::create_dir(&home).unwrap();
        assert!(install(&app, &home).is_err());
        fs::write(&cli, []).unwrap();
        assert!(install(&app, &home).is_err());
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        let link = install(&app, &home).unwrap();
        assert_eq!(link, home.join(".local/bin/hellas"));
        assert_eq!(fs::read_link(&link).unwrap(), cli);
        assert_eq!(install(&app, &home).unwrap(), link);

        fs::remove_file(&link).unwrap();
        symlink("/existing-hellas", &link).unwrap();
        assert!(install(&app, &home).is_err());
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("/existing-hellas"));

        fs::remove_file(&link).unwrap();
        fs::write(&link, b"existing executable").unwrap();
        assert!(install(&app, &home).is_err());
        assert_eq!(fs::read(&link).unwrap(), b"existing executable");
    }

    #[test]
    fn rejects_invalid_paths_and_redirected_install_directories() {
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path();
        let macos = home.join("Gate.app/Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        let app = macos.join("hellas-gate");
        let cli = macos.join("hellas");
        fs::write(&app, []).unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&app, &cli).unwrap();
        assert!(install(&app, home).is_err());
        fs::remove_file(&cli).unwrap();
        fs::copy(&app, &cli).unwrap();
        assert!(install(&app, Path::new("relative")).is_err());
        assert!(install(&home.join("hellas-gate"), home).is_err());
        assert!(!home.join(".local").exists());

        let other = home.join("other");
        fs::create_dir(&other).unwrap();
        let local = home.join(".local");
        symlink(&other, &local).unwrap();
        assert!(install(&app, home).is_err());
        fs::remove_file(&local).unwrap();
        fs::create_dir(&local).unwrap();
        symlink(&other, local.join("bin")).unwrap();
        assert!(install(&app, home).is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires a packaged Gate app"]
    fn packaged_cli_installs_and_runs() {
        let executable = PathBuf::from(std::env::var_os("GATE_PACKAGED_EXECUTABLE").unwrap());
        assert!(executable.is_file());
        let home = tempfile::tempdir().unwrap();
        let link = install(&executable, home.path()).unwrap();
        assert_eq!(link, home.path().join(".local/bin/hellas"));
        let output = std::process::Command::new(link)
            .env("HOME", home.path())
            .arg("--help")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("Hellas node CLI")
        );
    }
}
