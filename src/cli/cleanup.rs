use anyhow::{Context, Result};
use gameup::lifecycle::{DeferredCleanup, deferred_cleanup_registry_path};

pub(super) fn cmd_cleanup() -> Result<()> {
    let registry_path = deferred_cleanup_registry_path();
    let mut registry = DeferredCleanup::load_optional(&registry_path)?;
    if registry.items().is_empty() {
        println!("No deferred cleanup data.");
        return Ok(());
    }

    println!("Deferred cleanup items:");
    for path in registry.items() {
        println!("  {}", path.display());
    }
    let report = registry.cleanup()?;
    match std::fs::remove_file(&registry_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "cannot remove cleanup registry '{}'",
                    registry_path.display()
                )
            });
        }
    }
    println!(
        "Cleaned {} bytes from {} deferred items.",
        report.bytes_freed,
        report.removed_items.len()
    );
    Ok(())
}
