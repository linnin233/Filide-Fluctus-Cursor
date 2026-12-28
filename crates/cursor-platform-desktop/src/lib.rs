//! Composition of desktop services. Cursor takeover is supplied by native runtimes.
#![forbid(unsafe_code)]
use cursor_platform::{
    AppPaths, BackendDescriptor, BackendId, FileDialogKind, PlatformCapabilities,
    PlatformDiagnostics, PlatformServices, ServiceError,
};
use std::path::Path;
use std::sync::Arc;

pub fn native_services() -> Arc<dyn PlatformServices> {
    Arc::new(DesktopServices)
}

/// Prepares a GUI child process before eframe creates its first viewport.
/// macOS menu bar agents use `LSUIElement=true`; settings windows need the
/// regular activation policy so they have a visible Dock entry.
pub fn prepare_gui_process() -> Result<(), ServiceError> {
    #[cfg(target_os = "macos")]
    {
        cursor_platform_macos::overlay::set_gui_activation_policy_regular().map_err(|error| {
            ServiceError::Failed {
                operation: "activate settings GUI",
                message: error.to_string(),
            }
        })
    }
    #[cfg(not(target_os = "macos"))]
    Ok(())
}

/// Applies native window chrome that cannot be expressed by the shared GUI.
pub fn configure_gui_window_chrome() -> Result<(), ServiceError> {
    #[cfg(target_os = "macos")]
    {
        cursor_platform_macos::overlay::configure_gui_window_chrome(14.0).map_err(|error| {
            ServiceError::Failed {
                operation: "configure settings window",
                message: error.to_string(),
            }
        })
    }
    #[cfg(not(target_os = "macos"))]
    Ok(())
}

/// Strips Windows `\\?\` verbatim prefixes so `explorer.exe` opens canonicalized paths cleanly.
#[cfg(any(windows, test))]
pub(crate) fn normalize_windows_explorer_path(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

#[derive(Debug)]
pub struct DesktopServices;

impl PlatformServices for DesktopServices {
    fn backend(&self) -> BackendDescriptor {
        #[cfg(windows)]
        {
            BackendDescriptor::native_runtime_available(BackendId::Windows)
        }
        #[cfg(target_os = "macos")]
        {
            BackendDescriptor::native_runtime_experimental(BackendId::MacOs)
        }
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.backend()
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            BackendDescriptor::shared_only(BackendId::Unsupported)
        }
    }

    fn paths(&self) -> AppPaths {
        AppPaths::discover()
    }
    fn capabilities(&self) -> PlatformCapabilities {
        #[cfg(windows)]
        {
            let base = cursor_platform_win::services::WindowsServices.capabilities();
            PlatformCapabilities {
                cursor_overlay: true,
                file_dialogs: true,
                https: true,
                ..base
            }
        }
        #[cfg(target_os = "macos")]
        {
            PlatformCapabilities {
                cursor_overlay: true,
                file_dialogs: true,
                https: true,
                ..PlatformCapabilities::default()
            }
        }
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.capabilities()
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            PlatformCapabilities::default()
        }
    }
    fn diagnostics(&self) -> PlatformDiagnostics {
        #[cfg(windows)]
        {
            cursor_platform_win::services::WindowsServices.diagnostics()
        }
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.diagnostics()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            PlatformDiagnostics {
                os_version: std::env::consts::OS.into(),
                elevated: None,
                system_dpi: None,
            }
        }
    }
    fn http_get_bytes(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, ServiceError> {
        #[cfg(windows)]
        {
            cursor_platform_win::services::WindowsServices.http_get_bytes(url, max_bytes)
        }
        #[cfg(target_os = "macos")]
        {
            cursor_platform_macos::http::http_get_bytes(url, max_bytes).map_err(|error| {
                ServiceError::Failed {
                    operation: "HTTPS",
                    message: error.to_string(),
                }
            })
        }
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.http_get_bytes(url, max_bytes)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = (url, max_bytes);
            Err(ServiceError::Unsupported("HTTPS"))
        }
    }
    fn pick_file(&self, kind: FileDialogKind) -> Result<Option<std::path::PathBuf>, ServiceError> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let (title, ext) = match kind {
                FileDialogKind::CursorPack => ("Fluctus Cursor Pack", "ffcpack"),
                FileDialogKind::MotionPack => ("Fluctus Motion Pack", "ffmpack"),
                _ => ("Fingerprint JSON", "json"),
            };
            let dialog = rfd::FileDialog::new()
                .set_title(title)
                .add_filter(title, &[ext]);
            Ok(if kind == FileDialogKind::FingerprintExport {
                dialog.set_file_name("custom-fingerprints.json").save_file()
            } else {
                dialog.pick_file()
            })
        }
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.pick_file(kind)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = kind;
            Err(ServiceError::Unsupported("file dialogs"))
        }
    }
    fn open_folder(&self, path: &Path) -> Result<(), ServiceError> {
        #[cfg(target_os = "linux")]
        {
            cursor_platform_linux::services::LinuxServices.open_folder(path)
        }
        #[cfg(not(target_os = "linux"))]
        {
            std::fs::create_dir_all(path)?;
            #[cfg(windows)]
            let command = "explorer.exe";
            #[cfg(target_os = "macos")]
            let command = "open";
            #[cfg(not(any(windows, target_os = "macos")))]
            let command = "xdg-open";
            // Canonical absolute paths cannot be interpreted as command options.
            let canonical = std::fs::canonicalize(path)?;
            #[cfg(windows)]
            let arg = std::path::PathBuf::from(normalize_windows_explorer_path(
                &canonical.to_string_lossy(),
            ));
            #[cfg(not(windows))]
            let arg = canonical;
            std::process::Command::new(command).arg(arg).spawn()?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backend_descriptor_matches_the_host() {
        let backend = native_services().backend();
        #[cfg(windows)]
        assert_eq!(
            backend,
            BackendDescriptor::native_runtime_available(BackendId::Windows)
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            backend,
            BackendDescriptor::native_runtime_experimental(BackendId::MacOs)
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            backend.stage,
            cursor_platform::BackendStage::NativeRuntimePlanned
        );
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        assert_eq!(
            backend,
            BackendDescriptor::shared_only(BackendId::Unsupported)
        );
    }

    #[test]
    fn unsupported_runtime_is_reported_honestly() {
        let services = native_services();
        assert_eq!(
            services.capabilities().cursor_overlay,
            cfg!(any(windows, target_os = "macos"))
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            services.capabilities().https,
            cursor_platform_linux::http::is_available()
        );
        #[cfg(not(target_os = "linux"))]
        assert_eq!(
            services.capabilities().https,
            cfg!(any(windows, target_os = "macos"))
        );
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            assert!(matches!(
                services.http_get_bytes("https://example.com", 1),
                Err(ServiceError::Unsupported(_))
            ));
            assert_eq!(services.diagnostics().elevated, None);
            assert_eq!(services.diagnostics().system_dpi, None);
        }
    }

    #[test]
    fn strips_windows_verbatim_prefix_for_explorer() {
        assert_eq!(
            normalize_windows_explorer_path(r"\\?\C:\Users\Test\packs"),
            r"C:\Users\Test\packs"
        );
        assert_eq!(
            normalize_windows_explorer_path(r"\\?\UNC\server\share\packs"),
            r"\\server\share\packs"
        );
        assert_eq!(
            normalize_windows_explorer_path(r"C:\plain\path"),
            r"C:\plain\path"
        );
    }
}
