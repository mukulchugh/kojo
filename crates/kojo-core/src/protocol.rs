//! The universal Kojo protocol: vendor-free data contracts every station and adapter speaks.
//!
//! Hard invariants are encoded in types where possible:
//! - [`AutoMergeOff`] can only ever serialize as `false` and refuses `true` on read.
//! - [`ProofStatus::Live`] never counts as a pass (`LIVE != PASS`).
//! - [`VerdictStatus::Unknown`] never counts as a pass.
//! - [`MergePacket::validate`] enforces SHA-bound verdicts, fresh-context review and blind proof.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// Lifecycle of one unit of work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkState {
    Intake,
    Spec,
    Build,
    Review,
    Proof,
    MergeReady,
    Merged,
    Closed,
    Blocked,
}

/// What kind of ask this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkKind {
    Feature,
    Bug,
    Chore,
    Docs,
    Research,
    Signal,
}

/// T-shirt size from triage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Xs,
    S,
    M,
    L,
}

/// One unit of work, independent of which tracker holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    /// Tracker-neutral key, for example ABC-123.
    pub id: String,
    pub title: String,
    pub kind: WorkKind,
    pub state: WorkState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// Risk flags such as security or migration. Any flag adds the security review station.
    #[serde(default)]
    pub flags: Vec<String>,
    /// Opaque reference the tracker adapter understands (URL or id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_ref: Option<String>,
}

/// One acceptance criterion of a frozen spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Criterion {
    /// C1, C2, ...
    pub id: String,
    pub statement: String,
    /// How Witness proves it: test, preview, command, screenshot.
    pub proof_method: String,
}

/// A spec frozen by hash. Any change after freeze is a new version with a new hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenSpec {
    pub work_item_id: String,
    pub version: u32,
    /// sha256 of the normalized spec body.
    pub spec_hash: String,
    /// sha256 of the normalized criteria contract block.
    pub contract_hash: String,
    pub criteria: Vec<Criterion>,
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub out_of_scope: Vec<String>,
    /// RFC 3339.
    pub frozen_at: String,
}

/// Exclusive right to push one branch, held by one station run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchLease {
    pub branch: String,
    pub work_item_id: String,
    pub holder: String,
    /// Base branch tip the branch was cut from.
    pub base_sha: String,
    /// Unix seconds.
    pub acquired_at: i64,
    /// Unix seconds. An expired lease may be taken over.
    pub expires_at: i64,
}

impl BranchLease {
    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.expires_at
    }
}

/// Result of one deterministic gate or one station review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerdictStatus {
    Pass,
    Fail,
    /// Could not decide. Unknown is never a pass.
    Unknown,
}

/// Who produced a verdict or proof, so context separation can be checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Actor {
    /// spec, maker, critic, witness, sentinel, ...
    pub station: String,
    /// Opaque session or context id. Distinct ids mean distinct contexts.
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_family: Option<String>,
}

/// A verdict bound to one exact commit SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateVerdict {
    pub gate: String,
    pub sha: String,
    pub status: VerdictStatus,
    pub exit_code: i32,
    pub actor: Actor,
    #[serde(default)]
    pub fixes: Vec<String>,
}

impl GateVerdict {
    pub fn passes_on(&self, sha: &str) -> bool {
        self.status == VerdictStatus::Pass && self.sha == sha
    }
}

/// Outcome of proving one criterion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProofStatus {
    Pass,
    Fail,
    /// The feature is reachable on a preview, but nothing was proven. LIVE is never PASS.
    Live,
    Blocked,
}

impl ProofStatus {
    pub fn counts_as_pass(self) -> bool {
        matches!(self, ProofStatus::Pass)
    }
}

/// Evidence for one criterion on one SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofArtifact {
    pub criterion_id: String,
    pub sha: String,
    pub method: String,
    /// Link or path to the evidence (log, screenshot, recording).
    pub evidence: String,
    pub status: ProofStatus,
    pub actor: Actor,
}

/// Auto-merge flag that can only be false. Reading `true` fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoMergeOff;

impl Serialize for AutoMergeOff {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bool(false)
    }
}

impl<'de> Deserialize<'de> for AutoMergeOff {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if bool::deserialize(d)? {
            Err(serde::de::Error::custom(
                "allowAutoMerge must be false: Kojo never merges, a human merges every PR",
            ))
        } else {
            Ok(AutoMergeOff)
        }
    }
}

/// Risk tier. Tier 0 is decided by code only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tier {
    #[serde(rename = "tier:0")]
    Zero,
    #[serde(rename = "tier:1")]
    One,
}

/// The one-screen packet the human owner reads before merging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePacket {
    pub work_item_id: String,
    /// Opaque PR reference the VCS adapter understands.
    pub pr_ref: String,
    pub head_sha: String,
    pub base_branch: String,
    pub tier: Tier,
    pub verdicts: Vec<GateVerdict>,
    pub proofs: Vec<ProofArtifact>,
    pub criteria: Vec<String>,
    /// Steps only the owner may take (merge, migrations, releases).
    #[serde(default)]
    pub owner_actions: Vec<String>,
    #[serde(default)]
    pub allow_auto_merge: AutoMergeOff,
}

/// Required review gates and the stations that own them.
pub const REQUIRED_REVIEWS: [(&str, &str); 2] = [("critic", "review"), ("witness", "proof")];

impl MergePacket {
    /// Every reason this packet is not ready. Empty means ready for the human to merge.
    pub fn validate(&self, maker_session: &str, base_branch: &str, flagged: bool) -> Vec<String> {
        let mut why = Vec::new();
        if self.base_branch != base_branch {
            why.push(format!(
                "base is {}, expected {base_branch}",
                self.base_branch
            ));
        }
        for v in &self.verdicts {
            if v.sha != self.head_sha {
                why.push(format!(
                    "verdict {} is on {}, not the head {}",
                    v.gate,
                    short(&v.sha),
                    short(&self.head_sha)
                ));
            } else if v.status != VerdictStatus::Pass {
                why.push(format!("verdict {} is {:?}", v.gate, v.status).to_lowercase());
            }
        }
        let mut required: Vec<&str> = REQUIRED_REVIEWS.iter().map(|(s, _)| *s).collect();
        if flagged {
            required.push("sentinel");
        }
        let mut sessions: BTreeMap<&str, &str> = BTreeMap::new();
        for st in &required {
            let mine: Vec<&GateVerdict> = self
                .verdicts
                .iter()
                .filter(|v| v.gate.eq_ignore_ascii_case(st) && v.sha == self.head_sha)
                .collect();
            match mine.iter().find(|v| v.passes_on(&self.head_sha)) {
                Some(v) if mine.iter().all(|m| m.passes_on(&self.head_sha)) => {
                    sessions.insert(st, v.actor.session.as_str());
                }
                _ => why.push(format!(
                    "{st} pass on head {} is missing or has a non-pass verdict",
                    short(&self.head_sha)
                )),
            }
        }
        for (st, sess) in &sessions {
            if *sess == maker_session {
                why.push(format!(
                    "{st} ran in the maker's context; review and proof need a fresh context"
                ));
            }
        }
        if let (Some(c), Some(w)) = (sessions.get("critic"), sessions.get("witness")) {
            if c == w {
                why.push("witness shared the critic's context; proof must be blind".into());
            }
        }
        for c in &self.criteria {
            let ok = self.proofs.iter().any(|p| {
                &p.criterion_id == c && p.sha == self.head_sha && p.status.counts_as_pass()
            });
            if !ok {
                let live = self
                    .proofs
                    .iter()
                    .any(|p| &p.criterion_id == c && p.status == ProofStatus::Live);
                why.push(if live {
                    format!("criterion {c} is only LIVE; LIVE is never PASS")
                } else {
                    format!("criterion {c} has no PASS proof on the head SHA")
                });
            }
        }
        why
    }
}

fn short(s: &str) -> &str {
    &s[..s.len().min(12)]
}

/// Normalized PR state a VCS adapter reports. Gates read this, never a vendor API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrSnapshot {
    /// open, closed or merged.
    pub state: String,
    pub head_sha: String,
    pub base_branch: String,
    /// Commits the head is behind the base. None means unknown.
    #[serde(default)]
    pub behind_by: Option<u32>,
    /// clean, conflicting or unknown.
    pub mergeable: String,
    #[serde(default)]
    pub checks: Vec<CheckRun>,
    /// Unresolved review threads. None (missing) means unknown, and unknown is never ready.
    pub unresolved_threads: Option<u32>,
    /// PR labels. None (missing) means unknown: a stop or flag label could be hiding.
    pub labels: Option<Vec<String>>,
}

/// One CI check, already reduced to pass, fail or pending by the adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    pub name: String,
    /// pass, fail or pending.
    pub state: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_missing_threads_or_labels_is_unknown() {
        let full = serde_json::json!({"state": "open", "headSha": "a", "baseBranch": "staging", "mergeable": "clean", "unresolvedThreads": 0, "labels": []});
        let s: PrSnapshot = serde_json::from_value(full.clone()).unwrap();
        assert_eq!(s.unresolved_threads, Some(0));
        assert_eq!(s.labels, Some(vec![]));
        for k in ["unresolvedThreads", "labels"] {
            let mut v = full.clone();
            v.as_object_mut().unwrap().remove(k);
            let s: PrSnapshot = serde_json::from_value(v).unwrap();
            if k == "labels" {
                assert!(s.labels.is_none());
            } else {
                assert!(s.unresolved_threads.is_none());
            }
        }
    }

    fn actor(st: &str, s: &str) -> Actor {
        Actor {
            station: st.into(),
            session: s.into(),
            model_family: None,
        }
    }

    fn verdict(st: &str, sess: &str, sha: &str) -> GateVerdict {
        GateVerdict {
            gate: st.into(),
            sha: sha.into(),
            status: VerdictStatus::Pass,
            exit_code: 0,
            actor: actor(st, sess),
            fixes: vec![],
        }
    }

    fn packet() -> MergePacket {
        MergePacket {
            work_item_id: "ABC-1".into(),
            pr_ref: "1".into(),
            head_sha: "a".repeat(40),
            base_branch: "staging".into(),
            tier: Tier::One,
            verdicts: vec![
                verdict("critic", "s2", &"a".repeat(40)),
                verdict("witness", "s3", &"a".repeat(40)),
            ],
            proofs: vec![ProofArtifact {
                criterion_id: "C1".into(),
                sha: "a".repeat(40),
                method: "test".into(),
                evidence: "log".into(),
                status: ProofStatus::Pass,
                actor: actor("witness", "s3"),
            }],
            criteria: vec!["C1".into()],
            owner_actions: vec![],
            allow_auto_merge: AutoMergeOff,
        }
    }

    #[test]
    fn ready_packet() {
        assert!(packet().validate("s1", "staging", false).is_empty());
    }

    #[test]
    fn live_is_never_pass() {
        let mut p = packet();
        p.proofs[0].status = ProofStatus::Live;
        let why = p.validate("s1", "staging", false);
        assert!(
            why.iter().any(|w| w.contains("LIVE is never PASS")),
            "{why:?}"
        );
    }

    #[test]
    fn fresh_context_and_blind_proof() {
        let p = packet();
        assert!(p
            .validate("s2", "staging", false)
            .iter()
            .any(|w| w.contains("fresh context")));
        let mut p = packet();
        p.verdicts[1].actor.session = "s2".into();
        assert!(p
            .validate("s1", "staging", false)
            .iter()
            .any(|w| w.contains("blind")));
    }

    #[test]
    fn stale_sha_and_sentinel() {
        let mut p = packet();
        p.verdicts[0].sha = "b".repeat(40);
        assert!(!p.validate("s1", "staging", false).is_empty());
        assert!(packet()
            .validate("s1", "staging", true)
            .iter()
            .any(|w| w.contains("sentinel")));
    }

    #[test]
    fn auto_merge_cannot_be_true() {
        let mut v = serde_json::to_value(packet()).unwrap();
        assert_eq!(v["allowAutoMerge"], false);
        v["allowAutoMerge"] = serde_json::Value::Bool(true);
        assert!(serde_json::from_value::<MergePacket>(v).is_err());
    }

    #[test]
    fn lease_expiry() {
        let l = BranchLease {
            branch: "b".into(),
            work_item_id: "A-1".into(),
            holder: "h".into(),
            base_sha: "x".into(),
            acquired_at: 0,
            expires_at: 10,
        };
        assert!(!l.is_expired(5));
        assert!(l.is_expired(10));
    }
}
