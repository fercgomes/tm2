//! A write to an outside service, recorded before it is sent so it can be shown at once,
//! survive a restart and never be applied twice.

use crate::{Res, Store};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Verb {
    Approve,
    RequestChanges,
    Comment,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Sent {
    Pending,
    Confirmed,
    Failed(String),
}

/// A review on a pull request at one commit.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Action {
    pub verb: Verb,
    pub url: String,
    pub repo: String,
    pub number: u32,
    pub sha: String,
    pub body: String,
    /// Line comments posted with the review.
    #[serde(default)]
    pub comments: Vec<crate::triage::Comment>,
    pub state: Sent,
    pub at: u64,
}

impl Action {
    /// Equal reviews of the same commit share a key, so asking twice records one action.
    pub fn key(&self) -> String {
        // FNV-1a, written out because the key is stored and must not change between builds.
        let comments = self
            .comments
            .iter()
            .flat_map(|c| c.path.bytes().chain(c.body.bytes()));
        let hash = self
            .body
            .bytes()
            .chain(comments)
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ b as u64).wrapping_mul(0x100000001b3)
            });
        format!("{:?} {} {} {hash:x}", self.verb, self.url, self.sha)
    }
}

/// The service side of a review action.
pub trait Reviewer {
    /// Whether the service already holds this exact review from the signed-in user.
    fn already(&self, action: &Action) -> Res<bool>;
    fn submit(&self, action: &Action) -> Res<()>;
}

/// Sends every pending action once. Returns how many were handled.
/// An action interrupted after it was submitted is found by `already` on the next run.
pub fn send_pending(store: &Store, reviewer: &impl Reviewer) -> Res<usize> {
    let mut handled = 0;
    for mut action in store.load::<Action>("action")? {
        if action.state != Sent::Pending {
            continue;
        }
        let sent = reviewer.already(&action).and_then(|done| match done {
            true => Ok(()),
            false => reviewer.submit(&action),
        });
        action.state = match sent {
            Ok(()) => Sent::Confirmed,
            Err(error) => Sent::Failed(error.to_string()),
        };
        store.save("action", &action.key(), &action)?;
        let subject = format!("{} #{}", action.repo, action.number);
        let detail = format!(
            "commit {}, {} line comments",
            action.sha.get(..7).unwrap_or(&action.sha),
            action.comments.len()
        );
        match &action.state {
            Sent::Failed(error) => crate::audit(
                store,
                "tm2",
                &format!("Could not send {:?}", action.verb),
                &subject,
                error,
            ),
            _ => crate::audit(
                store,
                "tm2",
                &format!("Sent {:?} to GitHub", action.verb),
                &subject,
                &detail,
            ),
        }
        handled += 1;
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        held: RefCell<Vec<String>>,
        submits: Cell<u32>,
        fail: Cell<bool>,
    }

    impl Reviewer for Fake {
        fn already(&self, action: &Action) -> Res<bool> {
            Ok(self.held.borrow().contains(&action.key()))
        }
        fn submit(&self, action: &Action) -> Res<()> {
            if self.fail.get() {
                return Err("offline".into());
            }
            self.submits.set(self.submits.get() + 1);
            self.held.borrow_mut().push(action.key());
            Ok(())
        }
    }

    #[test]
    fn actions_are_sent_once_and_failures_can_be_retried() {
        let path = std::env::temp_dir().join(format!("tm2-action-{}.db", std::process::id()));
        std::fs::remove_file(&path).ok();
        let store = Store::open(&path).unwrap();
        let mut approve = Action {
            verb: Verb::Approve,
            url: "u".into(),
            repo: "o/r".into(),
            number: 1,
            sha: "abc".into(),
            body: String::new(),
            comments: Vec::new(),
            state: Sent::Pending,
            at: 1,
        };
        let state = |store: &Store| store.load::<Action>("action").unwrap()[0].state.clone();
        let github = Fake::default();

        // Asking twice records one action, and it is submitted once.
        store.save("action", &approve.key(), &approve).unwrap();
        store.save("action", &approve.key(), &approve).unwrap();
        assert_eq!(send_pending(&store, &github).unwrap(), 1);
        assert_eq!(send_pending(&store, &github).unwrap(), 0);
        assert_eq!((github.submits.get(), state(&store)), (1, Sent::Confirmed));

        // A crash after submitting leaves it pending; the next run must not submit again.
        store.save("action", &approve.key(), &approve).unwrap();
        send_pending(&store, &github).unwrap();
        assert_eq!((github.submits.get(), state(&store)), (1, Sent::Confirmed));

        // A different commit is a different review. Failure is recorded, retry sends it.
        approve.sha = "def".into();
        store
            .remove("action", &store.ids("action").unwrap()[0])
            .unwrap();
        store.save("action", &approve.key(), &approve).unwrap();
        github.fail.set(true);
        send_pending(&store, &github).unwrap();
        assert_eq!(state(&store), Sent::Failed("offline".into()));
        github.fail.set(false);
        store.save("action", &approve.key(), &approve).unwrap();
        send_pending(&store, &github).unwrap();
        assert_eq!((github.submits.get(), state(&store)), (2, Sent::Confirmed));
        std::fs::remove_file(&path).ok();
    }
}
