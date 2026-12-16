//! Runs system tools (kscreen-doctor, hyprctl, nvibrant...).
//!
//! Everything goes through [`Exec`], so tests swap the system for [`FakeExec`]
//! which replays canned outputs.

use crate::error::{CoreError, CoreResult};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Output of a finished tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status == 0
    }
}

pub trait Exec: Send + Sync {
    /// Runs `program` with `args` and waits for it.
    fn run(&self, program: &str, args: &[String]) -> CoreResult<Output>;

    /// Path to `program` if it's installed.
    fn which(&self, program: &str) -> Option<PathBuf>;

    /// Like [`Exec::run`], but a non-zero exit is an error.
    fn run_ok(&self, program: &str, args: &[String]) -> CoreResult<Output> {
        let output = self.run(program, args)?;

        if output.success() {
            Ok(output)
        } else {
            let detail = if output.stderr.trim().is_empty() { &output.stdout } else { &output.stderr };
            Err(CoreError::ToolFailed { program: program.to_string(), detail: last_lines(detail, 4) })
        }
    }
}

/// Last lines of an output, keeps error messages readable.
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.trim().lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// The real system tools, killed after `timeout`, with extra `env` on top
/// (the desktop session's vars when running from the service).
pub struct SystemExec {
    pub timeout: Duration,
    pub env: Vec<(String, String)>,
}

impl Default for SystemExec {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(15), env: Vec::new() }
    }
}

impl Exec for SystemExec {
    fn run(&self, program: &str, args: &[String]) -> CoreResult<Output> {
        let path = self.which(program).ok_or_else(|| CoreError::MissingTool(program.to_string()))?;
        let mut command = Command::new(path);
        command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        without_appimage_env(&mut command);
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        let mut child = command.spawn()?;

        // read on separate threads, otherwise output bigger than the pipe buffer
        // blocks the tool before it exits
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let out = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stdout.read_to_end(&mut text);
            text
        });
        let err = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stderr.read_to_end(&mut text);
            text
        });

        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::ToolFailed {
                    program: program.to_string(),
                    detail: crate::i18n::t("pas de réponse", "no answer"),
                });
            }
            std::thread::sleep(Duration::from_millis(10));
        };

        let stdout = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
        let stderr = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
        Ok(Output { status: status.code().unwrap_or(-1), stdout, stderr })
    }

    fn which(&self, program: &str) -> Option<PathBuf> {
        which(program)
    }
}

/// Env vars the AppImage sets (its libs, GTK modules, dirs) that we have to fix
/// for system tools, or they'd load our bundled copies. Either removed, or lists
/// (`PATH`, `XDG_DATA_DIRS`...) stripped of AppImage dirs. Nothing outside an AppImage.
pub fn appimage_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, Option<OsString>)> {
    let vars: Vec<(OsString, OsString)> = vars.collect();
    let Some(appdir) =
        vars.iter().find(|(key, _)| key == "APPDIR").map(|(_, value)| value.to_string_lossy().into_owned())
    else {
        return Vec::new();
    };
    let appdir = appdir.trim_end_matches('/');
    if appdir.is_empty() {
        return Vec::new();
    }

    let mut changes = Vec::new();
    for (key, value) in vars {
        if ["APPDIR", "APPIMAGE", "ARGV0", "OWD"].iter().any(|name| key == *name) {
            changes.push((key, None));
            continue;
        }
        let text = value.to_string_lossy();
        if !text.contains(appdir) {
            continue;
        }
        let kept: Vec<&str> = text.split(':').filter(|part| !part.is_empty() && !part.starts_with(appdir)).collect();
        changes.push((key, (!kept.is_empty()).then(|| OsString::from(kept.join(":")))));
    }
    changes
}

/// Runs `command` without the AppImage env (see [`appimage_env`]).
pub fn without_appimage_env(command: &mut Command) {
    for (key, value) in appimage_env(std::env::vars_os()) {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
}

/// Looks up `PATH`, like the shell does.
pub fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return is_executable(&path).then_some(path);
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(program)).find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Canned answer: program, expected args (any if none), output.
type Response = (String, Option<Vec<String>>, Output);

/// Fake system for tests. Every call is recorded and gets the answer set up for
/// its program + args, or for the program alone as a fallback.
#[derive(Default)]
pub struct FakeExec {
    responses: std::sync::Mutex<Vec<Response>>,
    pub calls: std::sync::Mutex<Vec<(String, Vec<String>)>>,
    missing: std::sync::Mutex<Vec<String>>,
}

impl FakeExec {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer for any call to `program`.
    pub fn on(self, program: &str, stdout: &str) -> Self {
        self.responses.lock().unwrap().push((
            program.to_string(),
            None,
            Output { status: 0, stdout: stdout.to_string(), stderr: String::new() },
        ));
        self
    }

    /// Answer (exit code + output) for any call to `program`.
    pub fn on_output(self, program: &str, output: Output) -> Self {
        self.responses.lock().unwrap().push((program.to_string(), None, output));
        self
    }

    /// Answer for one exact call.
    pub fn on_args(self, program: &str, args: &[&str], output: Output) -> Self {
        self.responses.lock().unwrap().push((
            program.to_string(),
            Some(args.iter().map(|arg| arg.to_string()).collect()),
            output,
        ));
        self
    }

    /// Program isn't installed.
    pub fn without(self, program: &str) -> Self {
        self.missing.lock().unwrap().push(program.to_string());
        self
    }

    pub fn calls(&self) -> Vec<(String, Vec<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Exec for FakeExec {
    fn run(&self, program: &str, args: &[String]) -> CoreResult<Output> {
        if self.missing.lock().unwrap().iter().any(|name| name == program) {
            return Err(CoreError::MissingTool(program.to_string()));
        }
        self.calls.lock().unwrap().push((program.to_string(), args.to_vec()));
        let responses = self.responses.lock().unwrap();
        let exact = responses.iter().find(|(name, expected, _)| name == program && expected.as_deref() == Some(args));
        let any = responses.iter().find(|(name, expected, _)| name == program && expected.is_none());
        Ok(exact.or(any).map(|(_, _, output)| output.clone()).unwrap_or_default())
    }

    fn which(&self, program: &str) -> Option<PathBuf> {
        let missing = self.missing.lock().unwrap().iter().any(|name| name == program);
        (!missing).then(|| PathBuf::from("/usr/bin").join(program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_variables_reach_the_tool() {
        let exec = SystemExec { env: vec![("LAST1_TEST_VAR".into(), "hello".into())], ..SystemExec::default() };
        let output = exec.run("sh", &["-c".into(), "echo $LAST1_TEST_VAR".into()]).unwrap();
        assert_eq!(output.stdout.trim(), "hello");
    }

    #[test]
    fn appimage_variables_are_cleaned_for_system_tools() {
        let vars = |list: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
            list.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
        };
        // outside an AppImage nothing changes
        assert!(appimage_env(vars(&[("PATH", "/usr/bin")]).into_iter()).is_empty());

        let changes = appimage_env(
            vars(&[
                ("APPDIR", "/tmp/.mount_abc/"),
                ("APPIMAGE", "/home/a/Last1Panel.AppImage"),
                ("PATH", "/tmp/.mount_abc/usr/bin:/usr/local/bin:/usr/bin"),
                ("XDG_DATA_DIRS", "/tmp/.mount_abc/usr/share:/usr/share"),
                ("GDK_PIXBUF_MODULE_FILE", "/tmp/.mount_abc/usr/lib/loaders.cache"),
                ("HOME", "/home/a"),
            ])
            .into_iter(),
        );
        let get = |name: &str| changes.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        assert_eq!(get("APPDIR"), Some(None));
        assert_eq!(get("APPIMAGE"), Some(None));
        assert_eq!(get("PATH"), Some(Some("/usr/local/bin:/usr/bin".into())));
        assert_eq!(get("XDG_DATA_DIRS"), Some(Some("/usr/share".into())));
        assert_eq!(get("GDK_PIXBUF_MODULE_FILE"), Some(None));
        assert_eq!(get("HOME"), None);
    }

    #[test]
    fn system_exec_reads_output_and_status() {
        let exec = SystemExec::default();
        let output = exec.run("sh", &["-c".into(), "echo hello; echo oops >&2; exit 3".into()]).unwrap();
        assert_eq!(output.status, 3);
        assert_eq!(output.stdout, "hello\n");
        assert_eq!(output.stderr, "oops\n");
    }

    #[test]
    fn run_ok_turns_failure_into_error() {
        let exec = SystemExec::default();
        let error = exec.run_ok("sh", &["-c".into(), "echo reason >&2; exit 1".into()]).unwrap_err();
        assert!(error.to_string().contains("reason"));
    }

    #[test]
    fn missing_program_is_reported() {
        let exec = SystemExec::default();
        let error = exec.run("last1-panel-missing-program", &[]).unwrap_err();
        assert!(matches!(error, CoreError::MissingTool(_)));
    }

    #[test]
    fn slow_program_is_stopped() {
        let exec = SystemExec { timeout: Duration::from_millis(100), env: Vec::new() };
        let started = Instant::now();
        assert!(exec.run("sleep", &["5".into()]).is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn fake_prefers_exact_arguments() {
        let fake = FakeExec::new().on("tool", "any").on_args(
            "tool",
            &["-j"],
            Output { status: 0, stdout: "json".into(), stderr: String::new() },
        );
        assert_eq!(fake.run("tool", &["-j".into()]).unwrap().stdout, "json");
        assert_eq!(fake.run("tool", &[]).unwrap().stdout, "any");
        assert_eq!(fake.calls().len(), 2);
    }
}
