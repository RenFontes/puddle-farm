use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

const DEFAULT_COOLDOWN_SECONDS: u64 = 600;

fn cooldown_seconds() -> u64 {
    std::env::var("ALERT_COOLDOWN_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_COOLDOWN_SECONDS)
}

fn should_send(key: &str) -> bool {
    static LAST_SENT: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let now = Instant::now();
    let cooldown = Duration::from_secs(cooldown_seconds());
    let mut last_sent = LAST_SENT
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    if let Some(previous) = last_sent.get(key) {
        if now.duration_since(*previous) < cooldown {
            return false;
        }
    }
    last_sent.insert(key.to_owned(), now);
    true
}

fn single_line(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

pub async fn notify_request_failure(operation: &str, error_message: &str) {
    let to = match std::env::var("ALERT_EMAIL_TO") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
        _ => {
            warn!(operation, "ALERT_EMAIL_TO is not configured; skipping alert email");
            return;
        }
    };

    if !should_send(operation) {
        warn!(operation, "Skipping duplicate alert email within cooldown");
        return;
    }

    let from = std::env::var("ALERT_EMAIL_FROM")
        .unwrap_or_else(|_| "puddle-farm@localhost".to_owned());
    let mailer = std::env::var("ALERT_MAILER").unwrap_or_else(|_| "msmtp".to_owned());
    let subject = format!("[Puddle Farm] Request failed: {}", single_line(operation));
    let body = format!(
        "Operation: {}\nError: {}\nTime (UTC): {}\n",
        operation,
        error_message,
        chrono::Utc::now().format("%Y-%m-%d %H:%M:%S")
    );

    let result = tokio::task::spawn_blocking(move || {
        send_mail_blocking(&mailer, &to, &from, &subject, &body)
    })
    .await;

    match result {
        Ok(Ok(())) => info!(operation, "Sent failure alert email"),
        Ok(Err(error)) => error!(%error, operation, "Could not send failure alert email"),
        Err(error) => error!(%error, operation, "Alert email task failed"),
    }
}

fn send_mail_blocking(
    mailer: &str,
    to: &str,
    from: &str,
    subject: &str,
    body: &str,
) -> Result<(), String> {
    let message = format!(
        "From: {}\r\nTo: {}\r\nSubject: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n",
        from, to, subject, body
    );

    let mut child = Command::new(mailer)
        .arg("--timeout=20")
        .arg("--")
        .arg(to)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start {mailer}: {error}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(message.as_bytes())
            .map_err(|error| format!("Could not write alert email: {error}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|error| format!("Could not wait for {mailer}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{mailer} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}
