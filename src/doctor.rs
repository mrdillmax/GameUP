//! Environment diagnostics for troubleshooting local installs and torrent transfers.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn has_failure(&self) -> bool {
        self.checks
            .iter()
            .any(|check| check.status == CheckStatus::Fail)
    }

    pub fn format_text(&self) -> String {
        let mut out = String::new();
        for check in &self.checks {
            let label = match check.status {
                CheckStatus::Pass => "PASS",
                CheckStatus::Warn => "WARN",
                CheckStatus::Fail => "FAIL",
            };
            out.push_str(&format!("{label} {}: {}\n", check.name, check.detail));
        }
        out
    }
}

fn executable_works(path: &Path) -> bool {
    let has_dir = path.parent().is_some_and(|p| !p.as_os_str().is_empty());
    if has_dir && !path.is_file() {
        return false;
    }
    std::process::Command::new(path)
        .arg("--help")
        .output()
        .is_ok()
}

fn seven_zip_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GAMEUP_7Z") {
        let path = PathBuf::from(path);
        return executable_works(&path).then_some(path);
    }
    ["7z", "7zz", "7za"]
        .iter()
        .map(PathBuf::from)
        .find(|path| executable_works(path))
}

fn check_permissions() -> DoctorCheck {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    static NEXT_PROBE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut created = None;
    for attempt in 0..16 {
        let id = NEXT_PROBE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let probe = cwd.join(format!(
            ".gameup-doctor-write-test-{}-{id}-{attempt}",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(_) => {
                let _ = std::fs::remove_file(&probe);
                created = Some(probe);
                break;
            }
            Err(_) => continue,
        }
    }
    let status = if cwd.is_dir() && created.is_some() {
        CheckStatus::Pass
    } else {
        CheckStatus::Fail
    };
    let detail = if status == CheckStatus::Pass {
        format!("current directory is writable: {}", cwd.display())
    } else {
        format!(
            "cannot create a temporary file in {}; fix directory permissions",
            cwd.display()
        )
    };
    DoctorCheck {
        name: "Permissions".into(),
        status,
        detail,
    }
}

fn check_disk(path: &Path) -> DoctorCheck {
    let space = crate::disk::disk_space_for_path(path);
    match space {
        Some(space) => DoctorCheck {
            name: "Disk space".into(),
            status: if space.available == 0 {
                CheckStatus::Fail
            } else {
                CheckStatus::Pass
            },
            detail: format!(
                "{} free of {} bytes at {}",
                space.available,
                space.total,
                path.display()
            ),
        },
        None => DoctorCheck {
            name: "Disk space".into(),
            status: CheckStatus::Warn,
            detail: format!("could not query filesystem space at {}", path.display()),
        },
    }
}

fn check_archive(path: Option<&Path>) -> Option<DoctorCheck> {
    path.map(|path| {
        let (status, detail) = if !path.exists() {
            (
                CheckStatus::Fail,
                format!("archive not found: {}", path.display()),
            )
        } else if !path.is_file() {
            (
                CheckStatus::Fail,
                format!("archive path is not a file: {}", path.display()),
            )
        } else if matches!(path.extension().and_then(|v| v.to_str()), Some(ext) if ext.eq_ignore_ascii_case("zip"))
        {
            match crate::ziparch::ZipArchive::open(path) {
                Ok(_) => (
                    CheckStatus::Pass,
                    format!("ZIP archive is readable: {}", path.display()),
                ),
                Err(err) => (
                    CheckStatus::Fail,
                    format!("ZIP archive is unreadable or corrupt: {}: {err}", path.display()),
                ),
            }
        } else {
            match std::fs::File::open(path) {
                Ok(_) => (
                    CheckStatus::Pass,
                    format!("archive file is openable: {}", path.display()),
                ),
                Err(err) => (
                    CheckStatus::Fail,
                    format!("archive is not readable: {}: {err}", path.display()),
                ),
            }
        };
        DoctorCheck {
            name: "Archive readability".into(),
            status,
            detail,
        }
    })
}

fn check_network(listen_port: u16) -> DoctorCheck {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], listen_port));
    match std::net::TcpListener::bind(address) {
        Ok(listener) => {
            let bound = listener
                .local_addr()
                .map(|addr| addr.port())
                .unwrap_or(listen_port);
            drop(listener);
            DoctorCheck {
                name: "Network/port".into(),
                status: CheckStatus::Pass,
                detail: format!("TCP listen port is available: {bound}"),
            }
        }
        Err(err) => DoctorCheck {
            name: "Network/port".into(),
            status: CheckStatus::Fail,
            detail: format!(
                "cannot bind TCP listen port {listen_port}: {err}; stop the conflicting process or choose another --listen-port"
            ),
        },
    }
}

pub fn run_doctor_with_options(archive: Option<&Path>, listen_port: u16) -> DoctorReport {
    let seven_zip = seven_zip_path();
    let (status, detail) = match seven_zip {
        Some(path) => (
            CheckStatus::Pass,
            format!("found executable: {}", path.display()),
        ),
        None => (
            CheckStatus::Warn,
            "7z/7zz/7za override not found or unusable; 7z/RAR clean reinstall requires 7-Zip"
                .into(),
        ),
    };

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut checks = vec![
        DoctorCheck {
            name: "7-Zip/RAR".into(),
            status,
            detail,
        },
        check_permissions(),
        check_disk(&cwd),
        check_network(listen_port),
    ];
    if let Some(check) = check_archive(archive) {
        checks.push(check);
    }
    DoctorReport { checks }
}

pub fn run_doctor() -> DoctorReport {
    run_doctor_with_options(None, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_formats_pass_fail_and_has_failure() {
        let report = DoctorReport {
            checks: vec![DoctorCheck {
                name: "Archive readability".into(),
                status: CheckStatus::Fail,
                detail: "archive not found".into(),
            }],
        };
        assert!(report.has_failure());
        assert_eq!(
            report.format_text(),
            "FAIL Archive readability: archive not found\n"
        );
    }

    #[test]
    fn permissions_check_creates_and_removes_a_probe() {
        let check = check_permissions();
        assert_eq!(check.status, CheckStatus::Pass);
        assert!(check.detail.contains("writable"));
    }

    #[test]
    fn network_check_rejects_an_occupied_tcp_port() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let check = check_network(port);
        assert_eq!(check.status, CheckStatus::Fail);
        assert!(check.detail.contains("cannot bind"));
        assert!(check.detail.contains("choose another"));
    }

    #[test]
    fn readable_zip_archive_passes_and_corrupt_zip_fails() {
        let dir = std::env::temp_dir().join(format!("gameup-doctor-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("ok.zip");
        let file = std::fs::File::create(&zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("a.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"a").unwrap();
        writer.finish().unwrap();

        let good = check_archive(Some(&zip)).unwrap();
        assert_eq!(good.status, CheckStatus::Pass);

        let bad = dir.join("bad.zip");
        std::fs::write(&bad, b"not a zip").unwrap();
        let bad = check_archive(Some(&bad)).unwrap();
        assert_eq!(bad.status, CheckStatus::Fail);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_archive_check_is_explicit_and_no_file_is_created() {
        let missing = std::env::temp_dir().join("gameup-doctor-missing-archive.zip");
        let _ = std::fs::remove_file(&missing);
        let report = run_doctor_with_options(Some(&missing), 0);
        let archive = report
            .checks
            .iter()
            .find(|check| check.name == "Archive readability")
            .expect("archive check");
        assert_eq!(archive.status, CheckStatus::Fail);
        assert!(archive.detail.contains("archive not found"));
    }

    #[test]
    fn executable_works_finds_bare_command_on_path() {
        assert!(executable_works(Path::new("sh")));
        assert!(!executable_works(Path::new(
            "gameup-definitely-missing-binary-xyz"
        )));
    }
}
