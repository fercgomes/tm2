//! A model called directly over an OpenAI-compatible chat API, such as OpenRouter.

use crate::{Profile, Raw, Request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::process::Command;
use tm2_core::Res;

#[derive(Deserialize)]
pub struct Api {
    /// The chat completions endpoint.
    url: String,
    /// Account name of the key in the system secret store, under the service "tm2".
    key: String,
}

/// Reads a secret from the macOS Keychain or the Linux secret service. tm2 stores none itself.
/// Reads a key from the system secret store: service "tm2", the given account.
pub fn secret(account: &str) -> Res<String> {
    let out = if cfg!(target_os = "macos") {
        Command::new("security")
            .args(["find-generic-password", "-s", "tm2", "-a", account, "-w"])
            .output()?
    } else {
        Command::new("secret-tool")
            .args(["lookup", "service", "tm2", "account", account])
            .output()?
    };
    if !out.status.success() {
        return Err(
            format!("No key named \"{account}\" for tm2 in the system secret store.").into(),
        );
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

pub fn run(api: Option<&Api>, profile: &Profile, request: &Request) -> Res<Raw> {
    let api = api.ok_or("The config has no [api] section.")?;
    let model = profile
        .model
        .as_deref()
        .ok_or("An api profile needs a model.")?;
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": request.prompt }],
        "usage": { "include": true }, // asks OpenRouter to report the cost
    });
    let mut response = ureq::post(&api.url)
        .header("Authorization", format!("Bearer {}", secret(&api.key)?))
        .send_json(body)?;
    let answer: Value = response.body_mut().read_json()?;
    let usage = &answer["usage"];
    let count = |v: &Value| v.as_u64().unwrap_or(0);
    let cached = count(&usage["prompt_tokens_details"]["cached_tokens"]);
    Ok(Raw {
        text: answer["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_owned(),
        model: Some(answer["model"].as_str().unwrap_or(model).to_owned()),
        input: count(&usage["prompt_tokens"]).saturating_sub(cached),
        cached,
        output: count(&usage["completion_tokens"]),
        cost: usage["cost"].as_f64(),
        session: None,
    })
}

/// TypeSafe's Jev decision model. The prompt is a JSON object with `state` and `questions`;
/// the answer is the JSON object of typed answers. The key is account "typesafe" in the secret store.
// shortcut: written from the public description of the API and never run against it (no key here); check field names on first use.
pub fn jev(profile: &Profile, request: &Request) -> Res<Raw> {
    let mut body: Value = serde_json::from_str(request.prompt)
        .map_err(|e| format!("A jev prompt must be JSON with state and questions: {e}"))?;
    let model = profile.model.as_deref().unwrap_or("jev-1");
    body["model"] = model.into();
    let mut response = ureq::post("https://api.typesafe.ai/v1/systemone")
        .header("Authorization", format!("Bearer {}", secret("typesafe")?))
        .send_json(body)?;
    let answer: Value = response.body_mut().read_json()?;
    let usage = &answer["usage"];
    let count = |names: [&str; 2]| names.iter().find_map(|n| usage[*n].as_u64()).unwrap_or(0);
    Ok(Raw {
        text: answer["answers"].to_string(),
        model: Some(answer["model"].as_str().unwrap_or(model).to_owned()),
        input: count(["input_tokens", "prompt_tokens"]),
        cached: 0,
        output: count(["output_tokens", "completion_tokens"]),
        cost: None, // priced from [prices] in the config
        session: None,
    })
}
