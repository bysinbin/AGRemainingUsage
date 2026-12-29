use crate::model::{
    BucketRemaining, CreditsInfo, DataSource, FetchErrorKind, FetchOutcome, ModelGroup,
    QuotaBucket, UsageSnapshot,
};
use crate::parser::{classify_cli_error, parse_usage_json};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use eframe::egui;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CLI_TIMEOUT: Duration = Duration::from_secs(15);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub enum FetcherCommand {
    RefreshNow,
    UpdateSettings {
        demo_mode: bool,
        refresh_interval_secs: u64,
        agy_path: Option<String>,
        mock_file: Option<PathBuf>,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
struct WorkerSettings {
    demo_mode: bool,
    refresh_interval_secs: u64,
    agy_path: Option<String>,
    mock_file: Option<PathBuf>,
}

pub struct FetcherWorker {
    cmd_tx: Sender<FetcherCommand>,
    handle: Option<JoinHandle<()>>,
}

impl FetcherWorker {
    pub fn spawn(
        egui_ctx: egui::Context,
        result_tx: Sender<FetchOutcome>,
        demo_mode: bool,
        refresh_interval_secs: u64,
        agy_path: Option<String>,
        mock_file: Option<PathBuf>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let settings = WorkerSettings {
            demo_mode,
            refresh_interval_secs: refresh_interval_secs.clamp(15, 3600),
            agy_path,
            mock_file,
        };

        let handle = thread::Builder::new()
            .name("ag-usage-fetcher".to_string())
            .spawn(move || worker_loop(egui_ctx, result_tx, cmd_rx, settings))
            .ok();

        Self { cmd_tx, handle }
    }

    pub fn send(&self, cmd: FetcherCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn shutdown(&mut self) {
        let _ = self.cmd_tx.send(FetcherCommand::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for FetcherWorker {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(FetcherCommand::Shutdown);
    }
}

fn should_pause_auto_poll(outcome: &FetchOutcome) -> bool {
    matches!(
        outcome.error,
        Some(
            FetchErrorKind::AgyNotFound
                | FetchErrorKind::CliOutdated { .. }
                | FetchErrorKind::NotAuthenticated { .. }
                | FetchErrorKind::ApiKeyUnsupported { .. }
        )
    )
}

fn worker_loop(
    egui_ctx: egui::Context,
    result_tx: Sender<FetchOutcome>,
    cmd_rx: Receiver<FetcherCommand>,
    mut settings: WorkerSettings,
) {
    // Run an immediate initial fetch on startup.
    let outcome = perform_fetch(&settings);
    let mut auto_poll_paused = should_pause_auto_poll(&outcome);
    let _ = result_tx.send(outcome);
    egui_ctx.request_repaint();

    loop {
        let next_msg = if auto_poll_paused {
            cmd_rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            let wait = Duration::from_secs(settings.refresh_interval_secs.clamp(15, 3600));
            cmd_rx.recv_timeout(wait)
        };

        match next_msg {
            Ok(FetcherCommand::RefreshNow) => {
                let outcome = perform_fetch(&settings);
                auto_poll_paused = should_pause_auto_poll(&outcome);
                let _ = result_tx.send(outcome);
                egui_ctx.request_repaint();
            }
            Ok(FetcherCommand::UpdateSettings {
                demo_mode,
                refresh_interval_secs,
                agy_path,
                mock_file,
            }) => {
                let changed = settings.demo_mode != demo_mode
                    || settings.agy_path != agy_path
                    || settings.mock_file != mock_file;
                settings.demo_mode = demo_mode;
                settings.refresh_interval_secs = refresh_interval_secs.clamp(15, 3600);
                settings.agy_path = agy_path;
                settings.mock_file = mock_file;
                if changed {
                    let outcome = perform_fetch(&settings);
                    auto_poll_paused = should_pause_auto_poll(&outcome);
                    let _ = result_tx.send(outcome);
                    egui_ctx.request_repaint();
                }
            }
            Ok(FetcherCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let outcome = perform_fetch(&settings);
                auto_poll_paused = should_pause_auto_poll(&outcome);
                let _ = result_tx.send(outcome);
                egui_ctx.request_repaint();
            }
        }
    }
}

fn perform_fetch(settings: &WorkerSettings) -> FetchOutcome {
    if let Some(ref mock_path) = settings.mock_file {
        return fetch_mock_file(mock_path);
    }
    if settings.demo_mode {
        return FetchOutcome::ok(demo_snapshot(Utc::now()), None);
    }
    fetch_live_usage(settings.agy_path.as_deref())
}

pub fn resolve_agy_binary(override_path: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(custom);
        if p.exists() {
            return Some(p);
        }
        // If user gave a bare command name (no separator), check PATH.
        if !custom.contains('\\') && !custom.contains('/') {
            return find_in_path(custom);
        }
        return None;
    }

    if let Some(found) = find_in_path("agy.exe").or_else(|| find_in_path("agy")) {
        return Some(found);
    }

    #[cfg(windows)]
    {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let candidate = PathBuf::from(local_app_data)
                .join("agy")
                .join("bin")
                .join("agy.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    None
}

fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

struct CmdOutput {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn run_command_with_timeout(program: &Path, args: &[&str], timeout: Duration) -> Result<CmdOutput, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Komut başlatılamadı ({}): {e}", program.display()))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let start = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("Süreç izleme hatası: {e}"));
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    Ok(CmdOutput {
        exit_code,
        stdout,
        stderr,
        timed_out,
    })
}

fn query_agy_version(binary: &Path) -> Option<String> {
    let out = run_command_with_timeout(binary, &["--version"], VERSION_TIMEOUT).ok()?;
    let combined = format!("{}\n{}", out.stdout, out.stderr);
    for token in combined.split_whitespace() {
        let clean = token.trim_start_matches('v').trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        if !clean.is_empty()
            && clean.chars().next().is_some_and(|c| c.is_ascii_digit())
            && clean.contains('.')
        {
            return Some(clean.to_string());
        }
    }
    None
}

pub fn fetch_live_usage(agy_override: Option<&str>) -> FetchOutcome {
    let now = Utc::now();
    let Some(binary) = resolve_agy_binary(agy_override) else {
        return FetchOutcome::err(FetchErrorKind::AgyNotFound, None, None, now);
    };

    let out = match run_command_with_timeout(&binary, &["usage", "--json"], CLI_TIMEOUT) {
        Ok(o) => o,
        Err(details) => {
            return FetchOutcome::err(
                FetchErrorKind::CommandFailed {
                    exit_code: None,
                    details,
                },
                None,
                None,
                now,
            );
        }
    };

    if out.timed_out {
        return FetchOutcome::err(
            FetchErrorKind::CommandFailed {
                exit_code: None,
                details: "agy usage --json zaman aşımına uğradı (15 sn).".to_string(),
            },
            Some(combine_output(&out.stdout, &out.stderr)),
            query_agy_version(&binary),
            now,
        );
    }

    if out.exit_code == Some(0) && !out.stdout.trim().is_empty() {
        match parse_usage_json(&out.stdout, DataSource::LiveCli, now) {
            Ok(snap) => {
                let version = query_agy_version(&binary);
                return FetchOutcome::ok(snap, version);
            }
            Err(err) => {
                return FetchOutcome::err(
                    err,
                    Some(combine_output(&out.stdout, &out.stderr)),
                    query_agy_version(&binary),
                    now,
                );
            }
        }
    }

    let version = query_agy_version(&binary);
    let primary_err = classify_cli_error(&out.stdout, &out.stderr, out.exit_code, version.clone());

    FetchOutcome::err(
        primary_err,
        Some(combine_output(&out.stdout, &out.stderr)),
        version,
        now,
    )
}

pub fn fetch_mock_file(path: &Path) -> FetchOutcome {
    let now = Utc::now();
    let label = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            return FetchOutcome::err(
                FetchErrorKind::CommandFailed {
                    exit_code: None,
                    details: format!("Mock dosya okunamadı ({}): {e}", path.display()),
                },
                None,
                None,
                now,
            );
        }
    };

    match parse_usage_json(&raw, DataSource::MockFile(label), now) {
        Ok(snap) => FetchOutcome::ok(snap, None),
        Err(err) => FetchOutcome::err(err, Some(raw), None, now),
    }
}

pub fn demo_snapshot(now: DateTime<Utc>) -> UsageSnapshot {
    let raw_demo = serde_json::json!({
        "status": "SUCCESS",
        "command": {
            "name": "usage",
            "data": {
                "plan_tier": "Google AI Pro (Demo)",
                "email": "ornek@antigravity.local",
                "credits": { "available": 2500, "overages_enabled": true },
                "groups": [
                    {
                        "name": "Gemini Models",
                        "buckets": [
                            { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.742 },
                            { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.885 }
                        ]
                    },
                    {
                        "name": "Claude & GPT Models",
                        "buckets": [
                            { "id": "3p-5h", "window": "5h", "remaining_fraction": 0.42 },
                            { "id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.91 }
                        ]
                    }
                ]
            }
        }
    });

    UsageSnapshot {
        fetched_at: now,
        source: DataSource::Demo,
        plan_tier: Some("Google AI Pro (Demo)".to_string()),
        email: Some("ornek@antigravity.local".to_string()),
        credits: Some(CreditsInfo {
            available: Some(2500.0),
            overages_enabled: Some(true),
            label: Some("AI Kredisi".to_string()),
        }),
        groups: vec![
            ModelGroup {
                name: "Gemini Models".to_string(),
                subtitle: None,
                buckets: vec![
                    QuotaBucket {
                        id: "gemini-5h".to_string(),
                        label: "5 Saatlik".to_string(),
                        window: Some("5h".to_string()),
                        remaining: BucketRemaining::Fraction(0.742),
                        reset_time: Some(now + ChronoDuration::hours(2) + ChronoDuration::minutes(41)),
                        disabled: false,
                    },
                    QuotaBucket {
                        id: "gemini-weekly".to_string(),
                        label: "Haftalık".to_string(),
                        window: Some("weekly".to_string()),
                        remaining: BucketRemaining::Fraction(0.885),
                        reset_time: Some(now + ChronoDuration::days(4) + ChronoDuration::hours(6)),
                        disabled: false,
                    },
                ],
            },
            ModelGroup {
                name: "Claude & GPT Models".to_string(),
                subtitle: None,
                buckets: vec![
                    QuotaBucket {
                        id: "3p-5h".to_string(),
                        label: "5 Saatlik".to_string(),
                        window: Some("5h".to_string()),
                        remaining: BucketRemaining::Fraction(0.42),
                        reset_time: Some(now + ChronoDuration::hours(1) + ChronoDuration::minutes(18)),
                        disabled: false,
                    },
                    QuotaBucket {
                        id: "3p-weekly".to_string(),
                        label: "Haftalık".to_string(),
                        window: Some("weekly".to_string()),
                        remaining: BucketRemaining::Fraction(0.91),
                        reset_time: Some(now + ChronoDuration::days(5) + ChronoDuration::hours(2)),
                        disabled: false,
                    },
                ],
            },
        ],
        raw_json: serde_json::to_string_pretty(&raw_demo).ok(),
    }
}

fn combine_output(stdout: &str, stderr: &str) -> String {
    let mut parts = Vec::new();
    if !stdout.trim().is_empty() {
        parts.push(format!("[stdout]\n{}", stdout.trim()));
    }
    if !stderr.trim().is_empty() {
        parts.push(format!("[stderr]\n{}", stderr.trim()));
    }
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_auto_poll_only_on_persistent_setup_errors() {
        let now = Utc::now();

        assert!(should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::AgyNotFound,
            None,
            None,
            now
        )));
        assert!(should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::CliOutdated {
                installed_version: Some("1.3.6".to_string()),
                details: "unexpected argument".to_string(),
            },
            None,
            Some("1.3.6".to_string()),
            now
        )));
        assert!(should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::NotAuthenticated {
                details: "sign in".to_string(),
            },
            None,
            None,
            now
        )));
        assert!(should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::ApiKeyUnsupported {
                details: "api key".to_string(),
            },
            None,
            None,
            now
        )));

        assert!(!should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::CommandFailed {
                exit_code: Some(1),
                details: "timeout".to_string(),
            },
            None,
            None,
            now
        )));
        assert!(!should_pause_auto_poll(&FetchOutcome::err(
            FetchErrorKind::ParseFailed {
                details: "bad json".to_string(),
            },
            None,
            None,
            now
        )));
        assert!(!should_pause_auto_poll(&FetchOutcome::ok(
            demo_snapshot(now),
            None
        )));
    }
}
