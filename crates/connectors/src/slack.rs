//! Slack, for sending the user a direct message.

use crate::Res;

/// Sends `text` to a member as a direct message from the bot the token belongs to.
// shortcut: never run against Slack (no token here); check on first use.
pub fn dm(token: &str, user: &str, text: &str) -> Res<()> {
    let mut response = ureq::post("https://slack.com/api/chat.postMessage")
        .header("Authorization", format!("Bearer {token}"))
        .send_json(serde_json::json!({ "channel": user, "text": text }))?;
    let answer: serde_json::Value = response.body_mut().read_json()?;
    match answer["ok"].as_bool() {
        Some(true) => Ok(()),
        _ => Err(format!(
            "Slack refused the message: {}",
            answer["error"].as_str().unwrap_or("no reason given")
        )
        .into()),
    }
}
