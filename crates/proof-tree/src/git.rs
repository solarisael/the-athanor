use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio},
};

use anyhow::{Context, Result, bail};

/// Repository hooks and the file monitor are commands, and `git add` can start both. A split index
/// would leave a shared file in the Git directory. Clean filters still run: the commit has their output.
pub fn git(args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("--no-replace-objects")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "core.splitIndex=false"])
        .args(args);
    command
}

pub fn bytes(command: &mut Command) -> Result<Vec<u8>> {
    let output = command.output().context("cannot run git")?;

    if !output.status.success() {
        return failed(command, &output);
    }

    Ok(output.stdout)
}

/// One value. Removes only Git's own newline, because a path can end in a space.
pub fn text(command: &mut Command) -> Result<String> {
    line(bytes(command)?)
}

/// The full object ID, or `None` when the revision does not exist.
pub fn resolve(revision: &str) -> Result<Option<String>> {
    let mut command = git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        revision,
    ]);
    let output = command.output().context("cannot run git")?;

    match output.status.code() {
        Some(0) => line(output.stdout).map(Some),
        Some(1) => Ok(None),
        _ => failed(&command, &output),
    }
}

fn line(bytes: Vec<u8>) -> Result<String> {
    let mut text = String::from_utf8(bytes).context("git output is not UTF-8")?;

    if text.ends_with('\n') {
        text.pop();
    }

    Ok(text)
}

fn failed<T>(command: &Command, output: &Output) -> Result<T> {
    let detail = String::from_utf8_lossy(&output.stderr);

    bail!("{command:?}: {}: {}", output.status, detail.trim())
}

/// One process for every blob of a diff. An initial commit can have thousands.
pub struct Blobs {
    child: Child,
    requests: ChildStdin,
    replies: BufReader<ChildStdout>,
}

impl Blobs {
    pub fn open() -> Result<Self> {
        let mut child = git(&["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("cannot run git")?;
        let requests = child.stdin.take().context("git has no input")?;
        let replies = child.stdout.take().context("git has no output")?;

        Ok(Self {
            child,
            requests,
            replies: BufReader::new(replies),
        })
    }

    /// One invalid byte must not exempt a source file, so the text is lossy.
    pub fn read(&mut self, id: &str) -> Result<String> {
        writeln!(self.requests, "{id}")?;

        let mut header = String::new();
        self.replies.read_line(&mut header)?;
        let size = header
            .trim_end()
            .split(' ')
            .nth(2)
            .and_then(|size| size.parse::<usize>().ok())
            .with_context(|| format!("cannot read Git blob {id}: {}", header.trim_end()))?;

        // Git ends each blob with a newline of its own.
        let mut content = vec![0; size + 1];
        self.replies.read_exact(&mut content)?;
        content.pop();

        Ok(String::from_utf8(content)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        // Every reply was read. A failure here cannot change a result.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
