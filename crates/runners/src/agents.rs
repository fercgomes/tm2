//! Coding agents, driven through each one's non-interactive JSON mode.

use crate::{Profile, Raw, Request};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use tm2_core::Res;

pub fn run(agent: &str, profile: &Profile, request: &Request) -> Res<Raw> {
    let model = profile.model.as_deref();
    // (program, arguments, flag that selects the model, prompt on standard input?)
    let (program, args, model_flag, stdin): (_, &[&str], _, _) = match agent {
        "claude" => (
            "claude",
            // Stream mode ends with the same result event as plain JSON mode, and reports each step before it.
            &["-p", "--output-format", "stream-json", "--verbose"],
            "--model",
            true,
        ),
        "codex" => (
            "codex",
            &["exec", "--json", "--skip-git-repo-check", "-"],
            "--model",
            true,
        ),
        "pi" => ("pi", &["-p", "--mode", "json"], "--model", false),
        "opencode" => ("opencode", &["run", "--format", "json"], "--model", false),
        other => return Err(format!("No runner is called \"{other}\".").into()),
    };
    let mut command = Command::new(program);
    match (agent, request.resume) {
        ("claude", Some(id)) => {
            command.args(args).args(["--resume", id]);
        }
        ("codex", Some(id)) => {
            command.args(["exec", "resume", "--json", "--skip-git-repo-check", id, "-"]);
        }
        (_, Some(_)) => return Err(format!("{agent} sessions cannot be continued yet.").into()),
        (_, None) => {
            command.args(args);
        }
    }
    if let Some(model) = model {
        command.args([model_flag, model]);
    }
    if !stdin {
        command.arg(request.prompt);
    }
    match (request.autonomous, agent) {
        (true, "claude") => drop(command.arg("--dangerously-skip-permissions")),
        (true, "codex") => drop(command.arg("--dangerously-bypass-approvals-and-sandbox")),
        _ => {}
    }
    if agent == "claude" && !request.tools.is_empty() {
        command.arg("--allowedTools").arg(request.tools.join(","));
    }
    let mut empty = None;
    if request.sandboxed {
        let locked: &[&str] = match agent {
            "claude" => &[
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--no-session-persistence",
            ],
            "codex" => &[
                "-s",
                "read-only",
                "--ephemeral",
                "--ignore-rules",
                "-c",
                "mcp_servers={}",
            ],
            "pi" => &[
                "--no-tools",
                "--no-extensions",
                "--no-mcp",
                "--no-skills",
                "--no-context-files",
                "--no-prompt-templates",
                "--no-session",
            ],
            _ => &[],
        };
        command.args(locked);
        if agent == "opencode" {
            command.env("OPENCODE_CONFIG_CONTENT", r#"{"permission":{"*":"deny"}}"#);
        }
        // An empty folder: nothing for the agent to read or change.
        let dir = std::env::temp_dir().join(format!(
            "tm2-run-{}-{:x}",
            std::process::id(),
            tm2_core::now()
        ));
        std::fs::create_dir_all(&dir)?;
        command.current_dir(&dir);
        empty = Some(dir);
    } else if let Some(cwd) = request.cwd {
        command.current_dir(cwd);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start {program}: {e}"))?;
    let mut input = child.stdin.take().ok_or("no stdin")?;
    if stdin {
        input.write_all(request.prompt.as_bytes())?;
    }
    drop(input);
    // Drained on its own thread so a chatty agent cannot fill the pipe and stall.
    let mut errors = child.stderr.take().ok_or("no stderr")?;
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        errors.read_to_string(&mut text).ok();
        text
    });

    let mut raw = Raw::default();
    let mut failure = None;
    // Events are read one line at a time, so a long session is never held in memory.
    for line in BufReader::new(child.stdout.take().ok_or("no stdout")?).lines() {
        if let Ok(event) = serde_json::from_str::<Value>(&line?) {
            let read = match agent {
                "claude" => claude,
                "codex" => codex,
                "pi" => pi,
                _ => opencode,
            };
            read(&event, &mut raw, &mut failure);
            if let (Some(tell), Some(step)) = (request.progress, step(agent, &event)) {
                tell(&step);
            }
        }
    }
    let status = child.wait()?;
    if let Some(dir) = empty {
        std::fs::remove_dir_all(dir).ok();
    }
    let errors = errors.join().unwrap_or_default();
    if let Some(reason) = failure {
        return Err(reason.into());
    }
    if raw.text.is_empty() && !status.success() {
        let last = errors.lines().last().unwrap_or("it gave no reason");
        return Err(format!("{program} failed: {last}").into());
    }
    Ok(raw)
}

/// One line of progress from an event: what the agent said, or the tool or command it ran.
fn step(agent: &str, event: &Value) -> Option<String> {
    let short = |text: &str| text.chars().take(2000).collect::<String>();
    match (agent, event["type"].as_str()?) {
        ("claude", "assistant") => {
            let parts = event["message"]["content"].as_array()?;
            let lines = parts
                .iter()
                .filter_map(|part| match part["type"].as_str()? {
                    "text" => Some(short(part["text"].as_str()?)),
                    "tool_use" => Some(format!("[{}]", part["name"].as_str()?)),
                    _ => None,
                });
            Some(lines.collect::<Vec<_>>().join("\n")).filter(|s| !s.is_empty())
        }
        ("codex", "item.completed") => match event["item"]["type"].as_str()? {
            "agent_message" => Some(short(event["item"]["text"].as_str()?)),
            "command_execution" => Some(format!("$ {}", short(event["item"]["command"].as_str()?))),
            _ => None,
        },
        _ => None,
    }
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn claude(event: &Value, raw: &mut Raw, failure: &mut Option<String>) {
    if event["type"] != "result" {
        return;
    }
    let text = event["result"].as_str().unwrap_or("").to_owned();
    if event["is_error"] == true {
        *failure = Some(text);
        return;
    }
    let usage = &event["usage"];
    raw.text = text;
    raw.session = event["session_id"].as_str().map(Into::into);
    raw.input = count(&usage["input_tokens"]) + count(&usage["cache_creation_input_tokens"]);
    raw.cached = count(&usage["cache_read_input_tokens"]);
    raw.output = count(&usage["output_tokens"]);
    raw.cost = event["total_cost_usd"].as_f64();
    raw.model = event["modelUsage"]
        .as_object()
        .and_then(|m| m.keys().next().cloned());
}

fn codex(event: &Value, raw: &mut Raw, failure: &mut Option<String>) {
    match event["type"].as_str() {
        Some("thread.started") => raw.session = event["thread_id"].as_str().map(Into::into),
        Some("item.completed") if event["item"]["type"] == "agent_message" => {
            raw.text = event["item"]["text"].as_str().unwrap_or("").to_owned();
        }
        Some("turn.completed") => {
            let usage = &event["usage"];
            let cached = count(&usage["cached_input_tokens"]);
            raw.input += count(&usage["input_tokens"]).saturating_sub(cached);
            raw.cached += cached;
            raw.output += count(&usage["output_tokens"]);
        }
        Some("error") => *failure = event["message"].as_str().map(Into::into),
        Some("turn.failed") => *failure = event["error"]["message"].as_str().map(Into::into),
        _ => {}
    }
}

fn pi(event: &Value, raw: &mut Raw, failure: &mut Option<String>) {
    if event["type"] != "turn_end" {
        return;
    }
    let message = &event["message"];
    if message["stopReason"] == "error" {
        *failure = Some(
            message["errorMessage"]
                .as_str()
                .unwrap_or("pi failed")
                .to_owned(),
        );
        return;
    }
    let parts = message["content"].as_array().map_or(&[][..], |v| v);
    raw.text = parts.iter().filter_map(|p| p["text"].as_str()).collect();
    let usage = &message["usage"];
    raw.input += count(&usage["input"]) + count(&usage["cacheWrite"]);
    raw.cached += count(&usage["cacheRead"]);
    raw.output += count(&usage["output"]);
    raw.cost = Some(raw.cost.unwrap_or(0.) + usage["cost"]["total"].as_f64().unwrap_or(0.));
    raw.model = message["model"].as_str().map(Into::into);
}

/// Written from opencode's event names; not yet checked against a successful run.
fn opencode(event: &Value, raw: &mut Raw, failure: &mut Option<String>) {
    let part = &event["part"];
    match event["type"].as_str() {
        Some("text") => raw.text = part["text"].as_str().unwrap_or("").to_owned(),
        Some("step_finish") => {
            let tokens = &part["tokens"];
            raw.input += count(&tokens["input"]) + count(&tokens["cache"]["write"]);
            raw.cached += count(&tokens["cache"]["read"]);
            raw.output += count(&tokens["output"]);
            raw.cost = Some(raw.cost.unwrap_or(0.) + part["cost"].as_f64().unwrap_or(0.));
        }
        Some("error") => *failure = event["error"]["message"].as_str().map(Into::into),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(
        reader: fn(&Value, &mut Raw, &mut Option<String>),
        lines: &[&str],
    ) -> (Raw, Option<String>) {
        let (mut raw, mut failure) = (Raw::default(), None);
        for line in lines {
            reader(&serde_json::from_str(line).unwrap(), &mut raw, &mut failure);
        }
        (raw, failure)
    }

    // Each case is trimmed from that agent's real output.
    #[test]
    fn reads_each_agents_events() {
        let (raw, _) = read(
            claude,
            &[
                r#"{"type":"result","is_error":false,"result":"OK","total_cost_usd":0.49,"usage":{"input_tokens":2,"cache_creation_input_tokens":30751,"cache_read_input_tokens":12490,"output_tokens":4},"modelUsage":{"claude-fable-5-2":{}}}"#,
            ],
        );
        assert_eq!(
            (raw.text.as_str(), raw.input, raw.cached, raw.output),
            ("OK", 30753, 12490, 4)
        );
        assert_eq!(
            (raw.cost, raw.model.as_deref()),
            (Some(0.49), Some("claude-fable-5-2"))
        );

        let (raw, _) = read(
            codex,
            &[
                r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"OK"}}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":18151,"cached_input_tokens":151,"output_tokens":5}}"#,
            ],
        );
        assert_eq!(
            (raw.text.as_str(), raw.input, raw.cached, raw.output),
            ("OK", 18000, 151, 5)
        );

        let (_, failure) = read(
            pi,
            &[
                r#"{"type":"turn_end","message":{"content":[],"stopReason":"error","errorMessage":"OAuth refresh failed"}}"#,
            ],
        );
        assert_eq!(failure.as_deref(), Some("OAuth refresh failed"));

        let (_, failure) = read(
            opencode,
            &[r#"{"type":"error","error":{"type":"provider.transport","message":"ECONNREFUSED"}}"#],
        );
        assert_eq!(failure.as_deref(), Some("ECONNREFUSED"));
    }
}
