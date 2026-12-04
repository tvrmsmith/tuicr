//! The refine call: the grouping prompt handed to `claude -p`, and the answer
//! read back. Claude Code owns the sign-in, the token refresh and wherever an
//! organization routes model traffic (a Claude apps gateway, for one); tuicr
//! only passes the prompt in and reads the answer out.
//!
//! **Why a subprocess.** Refine used to call Vertex AI directly over HTTPS,
//! because `gd-26r.24` measured the CLI at 2.0x and 1.8x the cost and 1.8x and
//! 1.7x the wall clock of the same model, prompt and effort called directly.
//! That was traded away on purpose: a work machine whose model traffic must go
//! through a gateway that only Claude Code can sign in to had no direct road,
//! and one road for every machine beats two to keep working. Everything Claude
//! Code would add around the prompt is turned off to claw back what it can:
//! no tools, an empty system prompt, no MCP servers, no skills or slash
//! commands, no CLAUDE.md files or auto-memory, and no project or local
//! settings from whatever repository is under review. It also runs from the
//! temp directory, so nothing in the reviewed repository is discovered. User
//! and managed settings still load, since that is where a gateway sign-in
//! lives.
//!
//! **One call, no vote.** Consensus of three was measured at $0.78 against
//! $0.26 for a fixture-1 accuracy *loss* (0.417 against 0.450), and a parallel
//! triple costs the slowest of three in wall clock. Determinism, the reason it
//! was bought, is supplied instead by persisting the grouping.
//!
//! The shipped arm is the `sonnet` alias at **low** effort, so it follows
//! whatever Claude Code maps Sonnet to rather than a pinned version. Sonnet 5.5
//! matched Opus 5.5 on both public fixtures at about half the cost. Effort is pinned with
//! no knob; the model is settable from `[grouping]` or the environment, because
//! one machine may want another model or a pinned id.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The default arm.
pub const DEFAULT_MODEL: &str = "sonnet";

/// The reasoning effort the call is pinned to, read by [`print_args`] so the
/// value sent can never drift from the value the feedback log (`gd-26r.43`)
/// records against it.
pub const REFINE_EFFORT: &str = "low";

/// What `[grouping]` said about the arm, if anything. `None` is the shipped
/// default, which is also what a config file with no `[grouping]` section
/// produces.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub model: Option<String>,
}

/// The model the call runs: `TUICR_REFINE_MODEL`, then
/// `[grouping].refine_model`, then [`DEFAULT_MODEL`]. The feedback log records
/// the same value, so the two can never disagree.
pub fn resolved_model(settings: &Settings) -> String {
    resolved_model_with(settings, &|name| std::env::var(name).ok())
}

fn resolved_model_with(settings: &Settings, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    lookup("TUICR_REFINE_MODEL")
        .filter(|value| !value.is_empty())
        .or_else(|| settings.model.clone())
        .unwrap_or_else(|| DEFAULT_MODEL.to_string())
}

/// The `claude` binary: `TUICR_CLAUDE_BIN`, else `claude` on `PATH`.
fn binary() -> OsString {
    std::env::var_os("TUICR_CLAUDE_BIN")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("claude"))
}

/// One refine call, start to finish. `timeout` bounds the whole exchange: a
/// `claude` still running when it runs out is killed, so nothing keeps billing
/// behind a wait that has already given up.
pub fn call(prompt: &str, timeout: Duration, settings: &Settings) -> Result<String, String> {
    call_with(&binary(), prompt, timeout, &resolved_model(settings))
}

fn call_with(bin: &OsStr, prompt: &str, timeout: Duration, model: &str) -> Result<String, String> {
    if model.starts_with("gemini-") {
        return Err(format!(
            "refine runs through Claude Code, which serves Claude models only, not `{model}`"
        ));
    }
    let mut command = Command::new(bin);
    command.args(print_args(model));
    let output = run(command, Some(prompt), timeout, "the refine call")?;
    answer_text(&output)
}

/// The flags for one non-interactive call with everything around the prompt
/// turned off. Kept apart from [`call_with`] so the test can pin them.
fn print_args(model: &str) -> Vec<String> {
    [
        "-p",
        "--output-format",
        "json",
        "--model",
        model,
        "--effort",
        REFINE_EFFORT,
        "--tools",
        "",
        "--system-prompt",
        "",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--setting-sources",
        "user",
        "--no-session-persistence",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// The answer text from `--output-format json`'s single result object.
fn answer_text(output: &Finished) -> Result<String, String> {
    let parsed: Option<Value> = serde_json::from_str(output.stdout.trim()).ok();
    let Some(result) = parsed else {
        return Err(format!(
            "the refine call returned no JSON ({}){}",
            output.status,
            stderr_tail(&output.stderr)
        ));
    };
    let text = result
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if result.get("is_error").and_then(Value::as_bool) == Some(true) || !output.success {
        let reason = if text.trim().is_empty() {
            result
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        } else {
            text.trim()
        };
        return Err(format!("the refine call failed: {reason}"));
    }
    if text.trim().is_empty() {
        return Err("the refine call returned no answer text".to_string());
    }
    Ok(text.to_string())
}

/// How long the login check may take.
const LOGIN_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether Claude Code reports a sign-in, from `claude auth status`.
pub fn check_login() -> Result<(), String> {
    check_login_with(&binary())
}

fn check_login_with(bin: &OsStr) -> Result<(), String> {
    let mut command = Command::new(bin);
    command.args(["auth", "status", "--json"]);
    let output = run(command, None, LOGIN_CHECK_TIMEOUT, "the login check")?;
    let status: Option<Value> = serde_json::from_str(output.stdout.trim()).ok();
    match status.as_ref().and_then(|value| value.get("loggedIn")) {
        Some(Value::Bool(true)) => Ok(()),
        Some(Value::Bool(false)) => Err(
            "not signed in: press l to run `claude auth login`, or run `claude` and `/login`"
                .to_string(),
        ),
        _ => Err(format!(
            "`claude auth status` did not report a sign-in ({}){}",
            output.status,
            stderr_tail(&output.stderr)
        )),
    }
}

/// Runs `claude auth login` in the foreground. stdout goes to stderr, so it
/// never lands in tuicr's own stdout.
pub fn log_in() -> Result<(), String> {
    let status = Command::new(binary())
        .args(["auth", "login"])
        .stdout(std::io::stderr())
        .status()
        .map_err(|error| format!("could not run claude: {error}"))?;
    if !status.success() {
        return Err(format!("claude login exited with {status}"));
    }
    Ok(())
}

struct Finished {
    success: bool,
    status: String,
    stdout: String,
    stderr: String,
}

/// Runs `command` with `stdin` written to it, killing it if `timeout` passes
/// first. Output is drained on threads, so a full pipe never stalls the child.
fn run(
    mut command: Command,
    stdin: Option<&str>,
    timeout: Duration,
    what: &str,
) -> Result<Finished, String> {
    let deadline = Instant::now() + timeout;
    command
        .current_dir(std::env::temp_dir())
        .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not run claude: {error}"))?;
    let writer = stdin.map(|text| {
        let mut pipe = child.stdin.take().expect("stdin was piped");
        let text = text.to_string();
        thread::spawn(move || {
            // A child that exits early closes the pipe; its exit says why.
            let _ = pipe.write_all(text.as_bytes());
        })
    });
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    // Past the deadline the pipe threads are left to finish on their own: a
    // grandchild can hold a pipe open after the child is killed, and joining
    // them would keep the caller waiting on it.
    let status =
        wait_until(&mut child, deadline).ok_or_else(|| format!("{what} ran out of time"))?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    Ok(Finished {
        success: status.success(),
        status: status.to_string(),
        stdout,
        stderr,
    })
}

/// The child's exit, or `None` after killing it at the deadline.
fn wait_until(child: &mut Child, deadline: Instant) -> Option<std::process::ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    })
}

/// The last line of stderr, which is where `claude` explains itself.
fn stderr_tail(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| format!(": {}", line.trim()))
        .unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fake `claude` that records its arguments and stdin, then runs `body`.
    fn stub(dir: &tempfile::TempDir, body: &str) -> OsString {
        let path = dir.path().join("claude");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{args}\"\ncat > \"{stdin}\"\n\
             printf '%s' \"$CLAUDE_CODE_DISABLE_CLAUDE_MDS\" > \"{env}\"\n{body}\n",
            args = dir.path().join("args").display(),
            stdin = dir.path().join("stdin").display(),
            env = dir.path().join("env").display(),
        );
        std::fs::write(&path, script).expect("stub written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("stub executable");
        path.into_os_string()
    }

    fn read(dir: &tempfile::TempDir, name: &str) -> String {
        std::fs::read_to_string(dir.path().join(name)).unwrap_or_default()
    }

    #[test]
    fn the_prompt_goes_in_on_stdin_with_everything_else_turned_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = stub(
            &dir,
            r#"echo '{"type":"result","subtype":"success","is_error":false,"result":"{\"groups\":[]}"}'"#,
        );

        let answer = call_with(
            &bin,
            "group these files",
            Duration::from_secs(10),
            "claude-opus-5",
        )
        .expect("a successful result is the answer");

        assert_eq!(answer, r#"{"groups":[]}"#);
        assert_eq!(read(&dir, "stdin"), "group these files");
        assert_eq!(read(&dir, "env"), "1");
        let args: Vec<String> = read(&dir, "args").lines().map(str::to_string).collect();
        assert_eq!(args, print_args("claude-opus-5"));
        for pair in [
            ["--tools", ""],
            ["--system-prompt", ""],
            ["--effort", "low"],
        ] {
            assert!(
                args.windows(2).any(|window| window == pair),
                "{pair:?} missing from {args:?}"
            );
        }
    }

    #[test]
    fn an_error_result_is_a_failure_with_its_own_words() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = stub(
            &dir,
            r#"echo '{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key"}'; exit 1"#,
        );
        let error = call_with(&bin, "p", Duration::from_secs(10), "claude-opus-5")
            .expect_err("an error result is not an answer");
        assert!(error.contains("Invalid API key"), "{error}");
    }

    #[test]
    fn no_json_names_the_exit_and_the_last_stderr_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = stub(&dir, "echo 'gateway unreachable' >&2; exit 2");
        let error = call_with(&bin, "p", Duration::from_secs(10), "claude-opus-5")
            .expect_err("no JSON is not an answer");
        assert!(error.contains("gateway unreachable"), "{error}");
    }

    #[test]
    fn a_call_past_its_deadline_is_killed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = stub(&dir, "sleep 30");
        let started = Instant::now();
        let error = call_with(&bin, "p", Duration::from_millis(300), "claude-opus-5")
            .expect_err("a call that never ends times out");
        assert!(error.contains("ran out of time"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_model_resolves_env_then_config_then_default() {
        let bare = |_: &str| None;
        assert_eq!(
            resolved_model_with(&Settings::default(), &bare),
            DEFAULT_MODEL
        );
        let configured = Settings {
            model: Some("claude-sonnet-4-5".into()),
        };
        assert_eq!(resolved_model_with(&configured, &bare), "claude-sonnet-4-5");
        let env = |name: &str| (name == "TUICR_REFINE_MODEL").then(|| "claude-haiku-4-5".into());
        assert_eq!(resolved_model_with(&configured, &env), "claude-haiku-4-5");
        let blank = |_: &str| Some(String::new());
        assert_eq!(
            resolved_model_with(&configured, &blank),
            "claude-sonnet-4-5"
        );
    }

    #[test]
    fn a_gemini_model_is_refused_before_anything_runs() {
        let error = call_with(
            OsStr::new("/nonexistent/claude"),
            "p",
            Duration::from_secs(1),
            "gemini-3-flash-preview",
        )
        .expect_err("gemini is not reachable through claude");
        assert!(error.contains("Claude models only"), "{error}");
    }

    #[test]
    fn the_login_check_reads_logged_in() {
        let dir = tempfile::tempdir().expect("tempdir");
        let yes = stub(
            &dir,
            r#"echo '{"loggedIn": true, "authMethod": "oauth_token"}'"#,
        );
        assert_eq!(check_login_with(&yes), Ok(()));

        let dir = tempfile::tempdir().expect("tempdir");
        let no = stub(&dir, r#"echo '{"loggedIn": false}'; exit 1"#);
        let error = check_login_with(&no).expect_err("logged out fails the check");
        assert!(error.contains("claude auth login"), "{error}");

        let missing = check_login_with(OsStr::new("/nonexistent/claude"))
            .expect_err("no claude fails the check");
        assert!(missing.contains("could not run claude"), "{missing}");
    }
}
