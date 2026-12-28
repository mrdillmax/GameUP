use crate::cli::args::DoctorArgs;
use crate::cli::common::load_settings;
use anyhow::{Context, Result};

pub(super) fn cmd_doctor(args: DoctorArgs) -> Result<()> {
    let settings = load_settings();
    let report =
        gameup::doctor::run_doctor_with_options(args.archive.as_deref(), settings.listen_port);
    let text = report.format_text();
    print!("{text}");
    if let Some(path) = args.log {
        let log = format!("Phase: doctor-start\n{text}Phase: checks-complete\n");
        std::fs::write(&path, log)
            .with_context(|| format!("failed to write doctor log {}", path.display()))?;
        println!("Log: {}", path.display());
    }
    Ok(())
}
