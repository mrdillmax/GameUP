//! Terminal setup/teardown guard for the interactive TUI.

use super::*;

pub(super) type TuiTerminal = Terminal<CrosstermBackend<std::io::Stdout>>;

/// Raw mode + alternate screen + mouse capture; the guard restores them.
pub(super) struct TerminalGuard {
    pub(super) terminal: TuiTerminal,
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
        let _ = self.terminal.show_cursor();
    }
}

/// Leave the alternate screen, release mouse capture, and disable raw mode.
/// Safe after a partially completed setup: the terminal commands that were
/// never sent are harmless no-ops.
fn restore_terminal() {
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
    let _ = disable_raw_mode();
}

pub(super) fn init_terminal() -> std::io::Result<TerminalGuard> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    let terminal = (|| -> std::io::Result<TuiTerminal> {
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        Terminal::new(CrosstermBackend::new(stdout))
    })();
    match terminal {
        Ok(terminal) => Ok(TerminalGuard { terminal }),
        Err(err) => {
            // Never leave the terminal in raw mode or on the alternate screen
            // after a failed setup.
            restore_terminal();
            Err(err)
        }
    }
}
