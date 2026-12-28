mod args;
mod cleanup;
mod common;
mod doctor;
mod history;
mod output;
mod plan;
mod profile;
mod share;
mod target;
mod torrent;
mod update;
mod verify;

use anyhow::{Context, Result};
use clap::Parser;

pub(crate) fn run() -> Result<()> {
    let cli = args::Cli::parse();
    match cli.command {
        // No subcommand: the interactive TUI over the same library core.
        None => gameup::tui::app::run().context("interactive TUI failed")?,
        Some(args::Command::Plan(args)) => plan::cmd_plan(args.target)?,
        Some(args::Command::Update(args)) => update::cmd_update(args)?,
        Some(args::Command::Install(args)) => update::cmd_install(args)?,
        Some(args::Command::Verify(args)) => verify::cmd_verify(args)?,
        Some(args::Command::CreateTorrent(args)) => torrent::cmd_create_torrent(args)?,
        Some(args::Command::Seed(args)) => torrent::cmd_seed(args)?,
        Some(args::Command::Share(args)) => share::cmd_share(args)?,
        Some(args::Command::Cleanup) => cleanup::cmd_cleanup()?,
        Some(args::Command::History(args)) => history::cmd_history(args)?,
        Some(args::Command::Rollback(args)) => history::cmd_rollback(args)?,
        Some(args::Command::Profile(args)) => profile::cmd_profile(args)?,
        Some(args::Command::Doctor(args)) => doctor::cmd_doctor(args)?,
    }
    Ok(())
}
