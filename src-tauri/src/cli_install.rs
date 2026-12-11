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
        macos.ends_with("MacOS")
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
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).with_context(|| format!("Cannot create {}", bin.display()))?;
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
    fn packaged_cli_installs_and_runs() {
        let Some(executable) = std::env::var_os("GATE_PACKAGED_EXECUTABLE") else {
            return;
        };
        let executable = PathBuf::from(executable);
        assert!(executable.is_file());
        let home = tempfile::tempdir().unwrap();
        let link = install(&executable, home.path()).unwrap();
        assert_eq!(link, home.path().join(".local/bin/hellas"));
        let output = std::process::Command::new(link)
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
