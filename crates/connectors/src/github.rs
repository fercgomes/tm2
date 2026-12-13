use crate::Res;
use serde_json::Value;
use std::cell::OnceCell;
use std::io::Read;
use std::process::Command;
use std::time::Duration;
use tm2_core::{Action, Pr, Reviewer, Verb, diff::UNAVAILABLE};
use ureq::Agent;

const REVIEW_REQUESTS: &str = r#"query {
  viewer { login }
  search(query: "is:pr is:open archived:false review-requested:@me", type: ISSUE, first: 60) {
    nodes { ... on PullRequest {
      url number title bodyText isDraft createdAt additions deletions changedFiles
      headRefName baseRefName headRefOid reviewDecision
      author { login }
      repository { nameWithOwner }
      commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      timelineItems(last: 10, itemTypes: REVIEW_REQUESTED_EVENT) { nodes { ... on ReviewRequestedEvent {
        createdAt requestedReviewer { ... on User { login } ... on Team { slug } } } } }
      reviewRequests(first: 20) { nodes { requestedReviewer { ... on User { login } ... on Team { name } } } }
      latestReviews(first: 20) { nodes { author { login } state } }
      latestOpinionatedReviews(first: 20) { nodes { author { login } state } }
      reviewThreads(first: 50) { totalCount nodes { isResolved comments { totalCount } } }
    } }
  }
}"#;

const THREADS: &str = r#"query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    reviewThreads(first: 50) { nodes { isResolved path line
      comments(first: 20) { nodes { author { login } bodyText } } } }
  } }
}"#;

/// Larger diffs are not stored or shown.
const DIFF_LIMIT: u64 = 5 << 20;

pub struct GitHub {
    agent: Agent,
    token: String,
    login: OnceCell<String>,
}

impl GitHub {
    /// Reuses the `gh` login, so tm2 keeps no GitHub secret of its own.
    pub fn new() -> Res<Self> {
        // A service started at login has no shell PATH, so the usual install places are tried too.
        let out = [
            "gh",
            "/opt/homebrew/bin/gh",
            "/usr/local/bin/gh",
            "/usr/bin/gh",
        ]
        .iter()
        .find_map(|gh| Command::new(gh).args(["auth", "token"]).output().ok())
        .ok_or("The GitHub CLI (gh) is not installed.")?;
        if !out.status.success() {
            return Err("Not signed in to GitHub. Run: gh auth login".into());
        }
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent("tm2")
            .build()
            .into();
        Ok(Self {
            agent,
            token: format!("Bearer {}", String::from_utf8(out.stdout)?.trim()),
            login: OnceCell::new(),
        })
    }

    /// Open pull requests waiting for the signed-in user's review.
    /// `team` holds the logins on the user's teams, for marking teammates' pull requests.
    pub fn review_requests(&self, team: &[String]) -> Res<Vec<Pr>> {
        self.search(REVIEW_REQUESTS, team)
    }

    /// The signed-in user's own open pull requests.
    pub fn mine(&self) -> Res<Vec<Pr>> {
        self.search(
            &REVIEW_REQUESTS.replace("review-requested:@me", "author:@me"),
            &[],
        )
    }

    fn search(&self, query: &str, team: &[String]) -> Res<Vec<Pr>> {
        let mut response = self
            .agent
            .post("https://api.github.com/graphql")
            .header("Authorization", &self.token)
            .send_json(serde_json::json!({ "query": query }))?;
        let body: Value = response.body_mut().read_json()?;
        let Some(nodes) = body["data"]["search"]["nodes"].as_array() else {
            let reason = body["errors"][0]["message"].as_str();
            return Err(reason
                .unwrap_or("GitHub sent an answer tm2 could not read.")
                .into());
        };
        let me = body["data"]["viewer"]["login"].as_str().unwrap_or("");
        self.login.set(me.into()).ok();
        Ok(nodes
            .iter()
            .filter(|n| n["url"].is_string())
            .map(|n| pull(n, me, team))
            .collect())
    }

    /// The review threads on one pull request: the first 50, with up to 20 comments each.
    pub fn threads(&self, repo: &str, number: u32) -> Res<Vec<tm2_core::Thread>> {
        let (owner, name) = repo
            .split_once('/')
            .ok_or("Not an owner/name repository.")?;
        let variables = serde_json::json!({ "owner": owner, "name": name, "number": number });
        let mut response = self
            .agent
            .post("https://api.github.com/graphql")
            .header("Authorization", &self.token)
            .send_json(serde_json::json!({ "query": THREADS, "variables": variables }))?;
        let body: Value = response.body_mut().read_json()?;
        let threads = &body["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"];
        let Some(threads) = threads.as_array() else {
            let reason = body["errors"][0]["message"].as_str();
            return Err(reason
                .unwrap_or("GitHub sent an answer tm2 could not read.")
                .into());
        };
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        Ok(threads
            .iter()
            .map(|t| tm2_core::Thread {
                path: text(&t["path"]),
                line: t["line"].as_u64().unwrap_or(0) as u32,
                resolved: t["isResolved"] == true,
                comments: t["comments"]["nodes"]
                    .as_array()
                    .map_or(&[][..], |v| v)
                    .iter()
                    .map(|c| (text(&c["author"]["login"]), text(&c["bodyText"])))
                    .collect(),
            })
            .collect())
    }

    /// Logins of everyone on the signed-in user's teams.
    pub fn team(&self) -> Res<Vec<String>> {
        let mut logins = Vec::new();
        let teams = self.get("https://api.github.com/user/teams?per_page=100")?;
        for team in teams.as_array().map_or(&[][..], |v| v) {
            let (Some(org), Some(slug)) = (
                team["organization"]["login"].as_str(),
                team["slug"].as_str(),
            ) else {
                continue;
            };
            for page in 1.. {
                let url = format!(
                    "https://api.github.com/orgs/{org}/teams/{slug}/members?per_page=100&page={page}"
                );
                let members = self.get(&url)?;
                let members = members.as_array().map_or(&[][..], |v| v);
                logins.extend(
                    members
                        .iter()
                        .filter_map(|m| m["login"].as_str().map(String::from)),
                );
                if members.len() < 100 {
                    break;
                }
            }
        }
        logins.sort();
        logins.dedup();
        Ok(logins)
    }

    /// A user's picture as encoded image bytes, about 64 pixels square.
    pub fn avatar(&self, login: &str) -> Res<Vec<u8>> {
        if !login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("not a plain login".into());
        }
        let mut bytes = Vec::new();
        let mut response = self
            .agent
            .get(format!("https://github.com/{login}.png?size=64"))
            .call()?;
        response
            .body_mut()
            .as_reader()
            .take(1 << 20)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// The pull request's diff. When GitHub refuses or the diff is too large, the text
    /// is `UNAVAILABLE` followed by the reason, so the refusal is stored and not retried.
    /// Network failures are errors, so they are retried.
    pub fn diff(&self, pr: &Pr) -> Res<String> {
        let url = format!(
            "https://api.github.com/repos/{}/pulls/{}",
            pr.repo, pr.number
        );
        let request = self
            .agent
            .get(url)
            .header("Authorization", &self.token)
            .header("Accept", "application/vnd.github.diff");
        let mut text = String::new();
        match request.call() {
            Ok(mut response) => {
                let body = response.body_mut().as_reader();
                body.take(DIFF_LIMIT + 1).read_to_string(&mut text)?;
            }
            Err(ureq::Error::StatusCode(code)) => {
                return Ok(format!(
                    "{UNAVAILABLE}GitHub would not provide this diff (HTTP {code})."
                ));
            }
            Err(other) => return Err(other.into()),
        }
        if text.len() as u64 > DIFF_LIMIT {
            return Ok(format!("{UNAVAILABLE}This diff is larger than 5 MB."));
        }
        Ok(text)
    }
}

impl GitHub {
    fn get(&self, url: &str) -> Res<Value> {
        let request = self.agent.get(url).header("Authorization", &self.token);
        Ok(request.call()?.body_mut().read_json()?)
    }

    fn login(&self) -> Res<&str> {
        if self.login.get().is_none() {
            let user = self.get("https://api.github.com/user")?;
            let login = user["login"]
                .as_str()
                .ok_or("GitHub did not say who is signed in.")?;
            self.login.set(login.into()).ok();
        }
        Ok(self.login.get().map_or("", |s| s))
    }
}

fn reviews_url(action: &Action) -> String {
    let (repo, number) = (&action.repo, action.number);
    format!("https://api.github.com/repos/{repo}/pulls/{number}/reviews")
}

impl Reviewer for GitHub {
    fn already(&self, action: &Action) -> Res<bool> {
        let me = self.login()?;
        let state = match action.verb {
            Verb::Approve => "APPROVED",
            Verb::RequestChanges => "CHANGES_REQUESTED",
            Verb::Comment => "COMMENTED",
        };
        // shortcut: reads the first 100 reviews only; page through if pull requests ever exceed that.
        let reviews = self.get(&format!("{}?per_page=100", reviews_url(action)))?;
        Ok(reviews.as_array().is_some_and(|list| {
            list.iter().any(|r| {
                r["user"]["login"] == me
                    && r["commit_id"] == action.sha.as_str()
                    && r["state"] == state
                    && (action.verb == Verb::Approve || r["body"] == action.body.as_str())
            })
        }))
    }

    fn submit(&self, action: &Action) -> Res<()> {
        let event = match action.verb {
            Verb::Approve => "APPROVE",
            Verb::RequestChanges => "REQUEST_CHANGES",
            Verb::Comment => "COMMENT",
        };
        let mut review = serde_json::json!({ "event": event, "commit_id": action.sha });
        if !action.body.is_empty() {
            review["body"] = action.body.as_str().into();
        }
        if !action.comments.is_empty() {
            let place = |c: &tm2_core::triage::Comment| serde_json::json!({ "path": c.path, "line": c.line, "side": "RIGHT", "body": c.body });
            review["comments"] = action.comments.iter().map(place).collect();
        }
        let request = self
            .agent
            .post(reviews_url(action))
            .header("Authorization", &self.token);
        match request.send_json(review) {
            Ok(_) => Ok(()),
            Err(ureq::Error::StatusCode(code)) => {
                Err(format!("GitHub refused the review (HTTP {code}).").into())
            }
            Err(other) => Err(other.into()),
        }
    }
}

fn pull(n: &Value, me: &str, team: &[String]) -> Pr {
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let count = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    let list = |v: &Value| v["nodes"].as_array().cloned().unwrap_or_default();
    let author = text(&n["author"]["login"]);

    // An opinionated review (approve, request changes) outranks a later plain comment.
    let opinions = list(&n["latestOpinionatedReviews"]);
    let reviews = list(&n["latestReviews"])
        .iter()
        .filter_map(|r| {
            let login = r["author"]["login"].as_str().filter(|l| *l != author)?;
            let opinion = opinions.iter().find(|o| o["author"]["login"] == login);
            Some((login.to_owned(), text(&opinion.unwrap_or(r)["state"])))
        })
        .collect();
    let requested = list(&n["reviewRequests"])
        .iter()
        .filter_map(|r| {
            let who = &r["requestedReviewer"];
            let team = who["name"].as_str().map(|name| format!("team {name}"));
            who["login"].as_str().map(String::from).or(team)
        })
        .collect();

    // When the user, or any team, was last asked; else the newest request; else when it was opened.
    let asks = list(&n["timelineItems"]);
    let mine = |a: &&Value| {
        a["requestedReviewer"]["login"] == me || a["requestedReviewer"]["slug"].is_string()
    };
    let asked = asks
        .iter()
        .rfind(mine)
        .or(asks.last())
        .map_or(&n["createdAt"], |a| &a["createdAt"]);

    let threads = list(&n["reviewThreads"]);
    let open = threads.iter().filter(|t| t["isResolved"] == false).count() as u32;
    Pr {
        url: text(&n["url"]),
        repo: text(&n["repository"]["nameWithOwner"]),
        number: count(&n["number"]),
        title: text(&n["title"]),
        body: n["bodyText"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(4000)
            .collect(),
        head: text(&n["headRefName"]),
        base: text(&n["baseRefName"]),
        sha: text(&n["headRefOid"]),
        additions: count(&n["additions"]),
        deletions: count(&n["deletions"]),
        files: count(&n["changedFiles"]),
        draft: n["isDraft"].as_bool().unwrap_or(false),
        decision: n["reviewDecision"].as_str().map(Into::into),
        checks: n["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"]
            .as_str()
            .map(Into::into),
        waiting: tm2_core::unix(asked.as_str().unwrap_or("")),
        team: author != me && team.contains(&author),
        author,
        reviews,
        requested,
        threads: count(&n["reviewThreads"]["totalCount"]),
        open,
        resolved: threads.len() as u32 - open,
        comments: threads
            .iter()
            .map(|t| count(&t["comments"]["totalCount"]))
            .sum(),
    }
}
