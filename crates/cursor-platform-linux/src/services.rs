//! Linux desktop services implementation for `PlatformServices`.

use std::path::{Path, PathBuf};

use cursor_platform::{
    AppPaths, BackendDescriptor, FileDialogKind, PlatformCapabilities, PlatformDiagnostics,
    PlatformServices, ServiceError,
};

use crate::session::{current_backend_descriptor, current_session, LinuxSessionKind};
use crate::{http, x11};

/// Extracts `PRETTY_NAME` from `/etc/os-release` without exposing identifying host data.
pub fn parse_os_release_pretty_name(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(value) = trimmed.strip_prefix("PRETTY_NAME=") {
            let unquoted = value.trim_matches(['"', '\'']).trim();
            if !unquoted.is_empty() {
                return Some(unquoted.to_owned());
            }
        }
    }
    None
}

#[derive(Debug)]
pub struct LinuxServices;

impl LinuxServices {
    fn has_dialog_tool() -> bool {
        #[cfg(target_os = "linux")]
        {
            http::command_exists("kdialog") || http::command_exists("zenity")
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn os_version_label() -> String {
        let distro = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|raw| parse_os_release_pretty_name(&raw))
            .unwrap_or_else(|| "Linux".to_owned());
        let session = match current_session() {
            LinuxSessionKind::X11 => "X11",
            LinuxSessionKind::Wayland => "Wayland",
            LinuxSessionKind::Unknown => "unknown session",
        };
        format!("{distro} ({session})")
    }

    #[cfg(target_os = "linux")]
    fn is_root() -> Option<bool> {
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        Some(unsafe { libc::geteuid() } == 0)
    }

    #[cfg(not(target_os = "linux"))]
    fn is_root() -> Option<bool> {
        None
    }
}

impl PlatformServices for LinuxServices {
    fn backend(&self) -> BackendDescriptor {
        current_backend_descriptor()
    }

    fn paths(&self) -> AppPaths {
        AppPaths::discover()
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            // Kept false until live Arch Linux desktop acceptance is recorded.
            cursor_overlay: false,
            file_dialogs: Self::has_dialog_tool(),
            https: http::is_available(),
            ..PlatformCapabilities::default()
        }
    }

    fn diagnostics(&self) -> PlatformDiagnostics {
        PlatformDiagnostics {
            os_version: Self::os_version_label(),
            elevated: Self::is_root(),
            system_dpi: x11::query_system_dpi(),
        }
    }

    fn http_get_bytes(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, ServiceError> {
        http::http_get_bytes(url, max_bytes).map_err(|error| ServiceError::Failed {
            operation: "HTTPS",
            message: error.to_string(),
        })
    }

    fn pick_file(&self, kind: FileDialogKind) -> Result<Option<PathBuf>, ServiceError> {
        #[cfg(target_os = "linux")]
        {
            pick_file_linux(kind)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = kind;
            Err(ServiceError::Unsupported("file dialogs"))
        }
    }

    fn open_folder(&self, path: &Path) -> Result<(), ServiceError> {
        std::fs::create_dir_all(path)?;
        let canonical = std::fs::canonicalize(path)?;
        std::process::Command::new("xdg-open")
            .arg(canonical)
            .spawn()?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn pick_file_linux(kind: FileDialogKind) -> Result<Option<PathBuf>, ServiceError> {
    use std::process::Command;

    let (title, ext) = match kind {
        FileDialogKind::CursorPack => ("Fluctus Cursor Pack", "ffcpack"),
        FileDialogKind::MotionPack => ("Fluctus Motion Pack", "ffmpack"),
        FileDialogKind::FingerprintImport | FileDialogKind::FingerprintExport => {
            ("Fingerprint JSON", "json")
        }
    };
    let is_save = kind == FileDialogKind::FingerprintExport;

    let output = if http::command_exists("kdialog") {
        let mut cmd = Command::new("kdialog");
        cmd.arg("--title").arg(title);
        if is_save {
            cmd.arg("--getsavefilename")
                .arg("custom-fingerprints.json")
                .arg(format!("*.{ext}|{title}"));
        } else {
            cmd.arg("--getopenfilename")
                .arg(".")
                .arg(format!("*.{ext}|{title}"));
        }
        cmd.output().map_err(|err| ServiceError::Failed {
            operation: "file dialog (kdialog)",
            message: err.to_string(),
        })?
    } else if http::command_exists("zenity") {
        let mut cmd = Command::new("zenity");
        cmd.arg("--file-selection")
            .arg(format!("--title={title}"))
            .arg(format!("--file-filter={title} | *.{ext}"));
        if is_save {
            cmd.arg("--save")
                .arg("--confirm-overwrite")
                .arg("--filename=custom-fingerprints.json");
        }
        cmd.output().map_err(|err| ServiceError::Failed {
            operation: "file dialog (zenity)",
            message: err.to_string(),
        })?
    } else {
        return Err(ServiceError::Unsupported(
            "file dialogs (install kdialog or zenity)",
        ));
    };

    if output.status.code() == Some(1) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(ServiceError::Failed {
            operation: "file dialog",
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    let selected = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if selected.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(selected)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arch_os_release_pretty_name() {
        let sample = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n";
        assert_eq!(
            parse_os_release_pretty_name(sample).as_deref(),
            Some("Arch Linux")
        );
        assert_eq!(parse_os_release_pretty_name("ID=arch\n"), None);
    }
}
