//! Agent terminals live in tmux, on tm2's own server, so they keep running when the window
//! closes. Every call here starts a process: call them from background threads only.

use std::process::Command;

/// tm2's own tmux server, apart from any the user runs.
const SOCKET: &str = "tm2";

/// Makes tmux invisible: no prefix key, no status line, the mouse scrolls, keys pass at once.
const CONFIG: &str = "set -g prefix None
unbind-key C-b
set -g status off
set -g mouse on
set -g escape-time 0
set -g history-limit 50000
set -g default-terminal xterm-256color
set -g remain-on-exit on
set -g focus-events on
";

fn config() -> String {
    let path = tm2_core::data_dir().join("tmux.conf");
    // Rewritten each time so a changed CONFIG takes effect on the next server start.
    std::fs::write(&path, CONFIG).ok();
    path.to_string_lossy().into_owned()
}

fn tmux() -> Command {
    let mut command = Command::new("tmux");
    command.args(["-L", SOCKET, "-f", &config()]);
    command
}

fn name(id: &str) -> String {
    format!("tm2-{id}")
}

/// Starts an agent in a folder, with its first message when there is one.
pub fn start(id: &str, agent: &str, folder: &str, message: &str) -> Result<(), String> {
    let mut command = tmux();
    command.args(["new-session", "-d", "-s", &name(id), "-c", folder]);
    // An empty agent is the user's shell, which tmux runs when given no program.
    if !agent.is_empty() {
        command.args(["--", agent]);
    }
    if !agent.is_empty() && !message.is_empty() {
        command.arg(message);
    }
    let out = command
        .output()
        .map_err(|e| format!("Could not run tmux: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// Ends an agent's terminal.
pub fn kill(id: &str) {
    tmux().args(["kill-session", "-t", &name(id)]).output().ok();
}

/// The program and arguments that show an agent's terminal: an attach to its tmux session.
pub fn attach(id: &str) -> (String, Vec<String>) {
    let args = [
        "-L",
        SOCKET,
        "-f",
        &config(),
        "attach-session",
        "-t",
        &name(id),
    ];
    ("tmux".into(), args.map(String::from).to_vec())
}

/// What tmux says about one agent's terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub id: String,
    /// The agent has exited; its last screen is still there.
    pub dead: bool,
    /// Unix time of the terminal's last output.
    pub activity: u64,
}

/// Every agent terminal tmux has, or none when its server is not running.
pub fn list() -> Vec<Pane> {
    let format = "#{session_name} #{pane_dead} #{window_activity}";
    let Ok(out) = tmux().args(["list-panes", "-a", "-F", format]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(parse)
        .collect()
}

fn parse(line: &str) -> Option<Pane> {
    let mut parts = line.split(' ');
    let id = parts.next()?.strip_prefix("tm2-")?.to_owned();
    Some(Pane {
        id,
        dead: parts.next()? == "1",
        activity: parts.next()?.parse().ok()?,
    })
}

/// Makes a worktree of the repository at `repo` on a new branch, in tm2's data folder.
pub fn worktree(repo: &str, branch: &str, id: &str) -> Result<String, String> {
    let path = tm2_core::data_dir().join("worktrees").join(id);
    let path = path.to_string_lossy().into_owned();
    let out = Command::new("git")
        .args(["-C", repo, "worktree", "add", "-b", branch, &path])
        .output()
        .map_err(|e| format!("Could not run git: {e}"))?;
    if out.status.success() {
        Ok(path)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// The checked-out branch when a folder is a linked git worktree, not a repository's main one.
pub fn branch_if_worktree(folder: &str) -> Option<String> {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        out.status.success().then_some(text)
    };
    let dirs = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ])?;
    let mut lines = dirs.lines();
    if lines.next()? == lines.next()? {
        return None;
    }
    let branch = git(&["branch", "--show-current"])?;
    Some(if branch.is_empty() {
        "detached".into()
    } else {
        branch
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_pane_line() {
        let pane = super::parse("tm2-18f0 1 1797200000").unwrap();
        assert_eq!(
            (pane.id.as_str(), pane.dead, pane.activity),
            ("18f0", true, 1797200000)
        );
        assert!(super::parse("other 0 1").is_none());
    }
}
