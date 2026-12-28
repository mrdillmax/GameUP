use crate::cli::args::{HistoryArgs, RollbackArgs};
use anyhow::Result;
use gameup::format::human;
use gameup::history::{self, HistoryInfo};

pub(super) fn cmd_history(args: HistoryArgs) -> Result<()> {
    let root = history::default_root();
    if args.clear {
        let report = history::cleanup(&root, args.target_dir.as_deref())?;
        if report.removed_entries == 0 {
            println!("No rollback history to clear.");
        } else {
            println!(
                "Cleared {} rollback history entr{} ({} bytes freed).",
                report.removed_entries,
                if report.removed_entries == 1 {
                    "y"
                } else {
                    "ies"
                },
                report.bytes_freed
            );
        }
        return Ok(());
    }
    if let Some(target) = args.target_dir {
        match history::lookup(&root, &target)? {
            Some(info) => print_history(&info),
            None => println!("No rollback history for '{}'.", target.display()),
        }
        return Ok(());
    }
    let entries = history::list(&root)?;
    if entries.is_empty() {
        println!("No rollback history.");
    } else {
        for info in &entries {
            print_history(info);
        }
    }
    Ok(())
}

fn print_history(info: &HistoryInfo) {
    println!("Rollback history for {}:", info.state.target.display());
    println!("  mode: {}", info.state.mode.label());
    println!("  backed up files: {}", info.state.files.len());
    println!("  added files: {}", info.state.added.len());
    println!(
        "  stored: {} ({} bytes stored)",
        human(info.stored_bytes),
        info.stored_bytes
    );
    println!("  created (unix): {}", info.state.created_unix_secs);
}

pub(super) fn cmd_rollback(args: RollbackArgs) -> Result<()> {
    let root = history::default_root();
    let report = history::rollback(&root, &args.target_dir)?;
    println!(
        "Restored {} file(s) ({} bytes restored); removed {} file(s) added by the update; \
         freed {} history bytes.",
        report.restored_files,
        report.bytes_restored,
        report.removed_added,
        report.history_bytes_freed
    );
    Ok(())
}
