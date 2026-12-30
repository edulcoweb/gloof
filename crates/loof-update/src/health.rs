//! The health proof and the probation verdict.
//!
//! The core of N, launched by the guardian with the transaction id, writes `health.json` once its
//! configuration loaded without fallback and every surface of its current generation is ready. The
//! guardian commits on a proof bound to its transaction and target version, and rolls
//! back when N exits first or the probation runs out.

use std::io;
use std::path::Path;
use std::time::Duration;

use loof_profile::install::update;
use serde::{Deserialize, Serialize};

/// Default probation: how long N has to prove its health (to be fixed by measurement on a slow VM).
pub const DEFAULT_PROBATION: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub transaction_id: String,
    pub version: String,
    /// The UI generation that reached readiness.
    pub generation: u64,
    pub unix_ms: u64,
}

impl Health {
    pub fn new(transaction_id: &str, version: &str, generation: u64) -> Self {
        Self {
            transaction_id: transaction_id.to_owned(),
            version: version.to_owned(),
            generation,
            unix_ms: crate::unix_ms(),
        }
    }

    /// Writes the proof in the transaction folder `dir`.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let body = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::write_atomic(&dir.join(update::HEALTH_FILE), &body)
    }

    /// The proof in `dir`, if a readable one is there.
    pub fn read(dir: &Path) -> Option<Self> {
        let body = std::fs::read_to_string(dir.join(update::HEALTH_FILE)).ok()?;
        serde_json::from_str(&body).ok()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Keep waiting.
    Wait,
    Commit,
    RollBack(String),
}

/// What the guardian does at one look during the probation.
pub fn probation_verdict(
    health: Option<&Health>,
    transaction_id: &str,
    target_version: &str,
    elapsed: Duration,
    probation: Duration,
    target_alive: bool,
) -> Verdict {
    match health {
        Some(proof)
            if proof.transaction_id == transaction_id && proof.version == target_version =>
        {
            Verdict::Commit
        }
        Some(proof) => Verdict::RollBack(format!(
            "health proof of another transaction or version ({} {})",
            proof.transaction_id, proof.version
        )),
        None if !target_alive => Verdict::RollBack("N exited before its health proof".into()),
        None if elapsed >= probation => {
            Verdict::RollBack(format!("no health proof within {} s", probation.as_secs()))
        }
        None => Verdict::Wait,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    const LIMIT: Duration = Duration::from_secs(120);

    #[test]
    fn a_proof_of_this_transaction_commits() {
        let proof = Health::new("t1", "0.2.0", 1);
        let early = Duration::from_secs(3);
        assert_eq!(
            probation_verdict(Some(&proof), "t1", "0.2.0", early, LIMIT, true),
            Verdict::Commit
        );
        // Even when N stopped right after writing it.
        assert_eq!(
            probation_verdict(Some(&proof), "t1", "0.2.0", early, LIMIT, false),
            Verdict::Commit
        );
    }

    #[test]
    fn a_foreign_proof_an_exit_or_the_deadline_rolls_back() {
        let stale = Health::new("t0", "0.2.0", 1);
        let short = Duration::from_secs(3);
        assert!(matches!(
            probation_verdict(Some(&stale), "t1", "0.2.0", short, LIMIT, true),
            Verdict::RollBack(_)
        ));
        let other_version = Health::new("t1", "0.1.9", 1);
        assert!(matches!(
            probation_verdict(Some(&other_version), "t1", "0.2.0", short, LIMIT, true),
            Verdict::RollBack(_)
        ));
        assert_eq!(
            probation_verdict(None, "t1", "0.2.0", short, LIMIT, false),
            Verdict::RollBack("N exited before its health proof".into())
        );
        assert!(matches!(
            probation_verdict(None, "t1", "0.2.0", LIMIT, LIMIT, true),
            Verdict::RollBack(_)
        ));
        assert_eq!(
            probation_verdict(None, "t1", "0.2.0", short, LIMIT, true),
            Verdict::Wait
        );
    }

    #[test]
    fn the_proof_survives_on_disk() {
        let root = Root::new("health");
        assert_eq!(Health::read(root.path()), None);
        let proof = Health::new("t1", "0.2.0", 3);
        proof.write(root.path()).unwrap();
        assert_eq!(Health::read(root.path()), Some(proof));
    }
}
