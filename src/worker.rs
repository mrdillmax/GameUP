//! Worker-thread guard shared by the front-ends: a panicking worker body
//! becomes an error result, so the UI hears back through its channel instead
//! of freezing on a screen that cannot be cancelled mid-flight.

/// Run a worker body, turning a panic into an error result.
pub fn guard_worker<T, F>(body: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => {
            let message = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic payload".to_string()
            };
            Err(format!("internal error: worker panicked: {message}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::guard_worker;

    #[test]
    fn guard_worker_passes_through_ok_and_err() {
        assert_eq!(guard_worker(|| Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            guard_worker(|| Err::<(), String>("boom".into())),
            Err("boom".into())
        );
    }

    #[test]
    fn guard_worker_turns_a_panic_into_an_error() {
        let result: Result<(), String> = guard_worker(|| panic!("worker exploded"));
        let Err(message) = result else {
            panic!("a panicking worker must not report success");
        };
        assert!(
            message.contains("worker exploded"),
            "the panic payload must reach the error screen: {message}"
        );
    }

    #[test]
    fn guard_worker_handles_string_payloads() {
        let result = guard_worker(|| -> Result<(), String> {
            std::panic::panic_any(String::from("owned payload"))
        });
        assert!(result.unwrap_err().contains("owned payload"));
    }
}