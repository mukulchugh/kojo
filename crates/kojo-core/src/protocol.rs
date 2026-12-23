//! The universal Kojo protocol: vendor-free data contracts every station and adapter speaks.
//!
//! Hard invariants are encoded in types where possible:
//! - [`AutoMergeOff`] can only ever serialize as `false` and refuses `true` on read.
//! - [`ProofStatus::Live`] never counts as a pass (`LIVE != PASS`).
//! - [`VerdictStatus::Unknown`] never counts as a pass.
//! - [`MergePacket::validate`] enforces SHA-bound verdicts, fresh-context review and blind proof.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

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

/// Schema tag of the typed handoff packet.
pub const HANDOFF_SCHEMA: &str = "kojo.handoff/v1";

/// A typed transition record between stations. It cites git by commit and blob SHA and never
/// holds file contents: when the two disagree, git wins and the packet is stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffV1 {
    pub schema: String,
    pub card: String,
    pub from_station: String,
    pub to_station: String,
    pub run_id: String,
    pub partition: String,
    pub base_sha: String,
    pub head_sha: String,
    pub spec_hash: String,
    pub contract_hash: String,
    pub decisions: Vec<HandoffDecision>,
    pub criteria: Vec<HandoffCriterion>,
    pub stale_gates: Vec<String>,
    pub lessons_cited: Vec<String>,
    pub context_digest: Vec<ContextDigestEntry>,
    pub proof: String,
    pub what_happened: String,
    pub why: String,
    pub next: String,
    pub needed_from_owner: String,
    pub what_did_not_run: String,
    pub open_risks: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffDecision {
    pub id: String,
    pub text: String,
    pub source: DecisionSource,
    #[serde(rename = "ref")]
    pub reference: String,
}

/// Where a decision was made. A claim by the sender; receivers check the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecisionSource {
    Owner,
    Spec,
    Adr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffCriterion {
    pub id: String,
    pub status: VerdictStatus,
    /// Empty only when the status is unknown.
    pub proof: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextDigestEntry {
    pub path: String,
    /// Git blob SHA at the merge base.
    pub sha: String,
}

/// What Critic and Witness see. An allowlist: a field added to [`HandoffV1`] stays hidden
/// until it is also added here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlindHandoffV1 {
    pub schema: String,
    /// Always "blind".
    pub view: &'static str,
    pub card: String,
    pub from_station: String,
    pub to_station: String,
    pub partition: String,
    pub base_sha: String,
    pub head_sha: String,
    pub spec_hash: String,
    pub contract_hash: String,
    pub decisions: Vec<HandoffDecision>,
    pub criteria: Vec<HandoffCriterion>,
    pub context_digest: Vec<ContextDigestEntry>,
}

/// The part of a packet one receiving station may read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum HandoffView {
    Full(Box<HandoffV1>),
    Blind(Box<BlindHandoffV1>),
}

impl HandoffV1 {
    /// Parse and validate. Checks shape, not truth: no file, network or git access.
    pub fn from_json(json: &str) -> Result<Self, Vec<String>> {
        let one = |e: serde_json::Error| vec![e.to_string()];
        let packet: Self = serde_json::from_str(json).map_err(one)?;
        // serde also reads a struct from an array and a unit enum from a map. Reject both.
        let plain: serde_json::Value = serde_json::from_str(json).map_err(one)?;
        if serde_json::to_value(&packet).map_err(one)? != plain {
            return Err(vec!["packet must use plain JSON objects and strings".into()]);
        }
        let why = packet.validate();
        why.is_empty().then_some(packet).ok_or(why)
    }

    /// Every reason this packet is malformed. Empty means valid.
    pub fn validate(&self) -> Vec<String> {
        const ID: &str = "must use only letters, digits, dot, underscore or dash";
        const HEX40: &str = "must be 40 lowercase hex characters";
        const HASH: &str = "must be sha256: and 64 lowercase hex characters";
        const STATION: &str = "is not a known station";
        const POINTER: &str = "must be a pointer: 1 to 512 printable ASCII characters, no space";
        let mut why = Vec::new();
        let mut need = |ok: bool, field: &str, rule: &str| {
            if !ok {
                why.push(format!("{field} {rule}"));
            }
        };
        let stations = crate::stations::names();
        let known = |s: &String| stations.contains(&s.as_str());
        let hash = |s: &str| s.strip_prefix("sha256:").is_some_and(|h| is_hex(h, 64));
        for (field, ok, rule) in [
            (
                "schema",
                self.schema == HANDOFF_SCHEMA,
                "must be kojo.handoff/v1",
            ),
            ("card", is_id(&self.card), ID),
            ("fromStation", known(&self.from_station), STATION),
            ("toStation", known(&self.to_station), STATION),
            ("baseSha", is_hex(&self.base_sha, 40), HEX40),
            ("headSha", is_hex(&self.head_sha, 40), HEX40),
            ("specHash", hash(&self.spec_hash), HASH),
            ("contractHash", hash(&self.contract_hash), HASH),
            ("runId", is_pointer(&self.run_id), POINTER),
            ("partition", is_pointer(&self.partition), POINTER),
            ("proof", is_pointer(&self.proof), POINTER),
        ] {
            need(ok, field, rule);
        }
        for (k, list) in [
            ("staleGates", &self.stale_gates),
            ("lessonsCited", &self.lessons_cited),
        ] {
            for (i, v) in list.iter().enumerate() {
                need(is_pointer(v), &format!("{k}[{i}]"), POINTER);
            }
        }

        let mut ids = BTreeSet::new();
        for (i, d) in self.decisions.iter().enumerate() {
            let at = |k: &str| format!("decisions[{i}].{k}");
            need(is_id(&d.id), &at("id"), ID);
            need(ids.insert(&d.id), "duplicate id in", "decisions");
            let ok = !trim_blank(&d.text).is_empty() && is_one_line(&d.text);
            need(ok, &at("text"), "must be one non-blank line");
            need(
                !d.text.contains(EM_DASH),
                &at("text"),
                "contains an em dash",
            );
            need(is_pointer(&d.reference), &at("ref"), POINTER);
        }

        let mut ids = BTreeSet::new();
        for (i, c) in self.criteria.iter().enumerate() {
            let at = |k: &str| format!("criteria[{i}].{k}");
            let number = c.id.strip_prefix('C').unwrap_or("");
            let ok = !number.starts_with('0') && !number.is_empty();
            let ok = ok && number.bytes().all(|b| b.is_ascii_digit());
            need(ok, &at("id"), "must be C and a number, such as C1");
            need(ids.insert(&c.id), "duplicate id in", "criteria");
            let ok = match c.proof.is_empty() {
                true => c.status == VerdictStatus::Unknown,
                false => is_pointer(&c.proof),
            };
            need(
                ok,
                &at("proof"),
                "must be a pointer, empty only when status is unknown",
            );
        }

        let mut paths = BTreeSet::new();
        for (i, f) in self.context_digest.iter().enumerate() {
            let at = |k: &str| format!("contextDigest[{i}].{k}");
            let segments_ok = f.path.split('/').all(|s| !matches!(s, "" | "." | ".."));
            let ok = segments_ok && is_one_line(&f.path) && !f.path.contains('\\');
            need(ok, &at("path"), "must be a repo-relative path on one line");
            need(
                !f.path.contains(EM_DASH),
                &at("path"),
                "contains an em dash",
            );
            need(paths.insert(&f.path), "duplicate path in", "contextDigest");
            need(is_hex(&f.sha, 40), &at("sha"), HEX40);
        }

        for (k, v) in [
            ("whatHappened", &self.what_happened),
            ("why", &self.why),
            ("next", &self.next),
            ("neededFromOwner", &self.needed_from_owner),
            ("whatDidNotRun", &self.what_did_not_run),
            ("openRisks", &self.open_risks),
        ] {
            need(!trim_blank(v).is_empty(), k, "must not be blank");
            need(!v.contains(EM_DASH), k, "contains an em dash");
        }
        why
    }

    /// The view for the receiving station. Critic and Witness never get the sender's prose.
    /// An invalid packet or an unknown station is an error, never a full packet.
    pub fn view_for(&self, station: &str) -> Result<HandoffView, Vec<String>> {
        let mut why = self.validate();
        if !crate::stations::names().contains(&station) {
            why.push(format!("view station is not a known station: {station}"));
        }
        if !why.is_empty() {
            return Err(why);
        }
        if !matches!(station, "critic" | "witness") {
            return Ok(HandoffView::Full(Box::new(self.clone())));
        }
        Ok(HandoffView::Blind(Box::new(BlindHandoffV1 {
            schema: self.schema.clone(),
            view: "blind",
            card: self.card.clone(),
            from_station: self.from_station.clone(),
            to_station: self.to_station.clone(),
            partition: self.partition.clone(),
            base_sha: self.base_sha.clone(),
            head_sha: self.head_sha.clone(),
            spec_hash: self.spec_hash.clone(),
            contract_hash: self.contract_hash.clone(),
            decisions: self.decisions.clone(),
            criteria: self.criteria.clone(),
            context_digest: self.context_digest.clone(),
        })))
    }
}

/// The card post for a valid packet. packages/kojo-edge renders the same bytes.
pub fn format_handoff(p: &HandoffV1) -> Result<String, Vec<String>> {
    let why = p.validate();
    if !why.is_empty() {
        return Err(why);
    }
    let rows = |items: Vec<String>| match items.is_empty() {
        true => " none".to_string(),
        false => format!("\n  - {}", items.join("\n  - ")),
    };
    let inline = |items: &[String]| match items.is_empty() {
        true => "none".to_string(),
        false => items.join(", "),
    };
    let decisions = p.decisions.iter().map(|d| {
        let source = format!("{:?}", d.source).to_lowercase();
        let text = trim_blank(&d.text);
        format!("{} ({source}, {}): {text}", d.id, d.reference)
    });
    let criteria = p.criteria.iter().map(|c| {
        let status = format!("{:?}", c.status).to_lowercase();
        let proof = if c.proof.is_empty() {
            "no proof"
        } else {
            &c.proof
        };
        format!("{} {status}: {proof}", c.id)
    });
    let files = p.context_digest.iter();
    let files = files.map(|f| format!("{} at {}", f.path, f.sha));
    let mut footer = p.from_station.clone();
    footer[..1].make_ascii_uppercase();

    Ok(format!(
        "**{} handoff from {} to {}**\n\n\
         **What happened:** {}\n\n\
         **Why:** {}\n\n\
         **Evidence:** {}\n\
         - Run: {} (partition {})\n\
         - Base SHA: {}\n\
         - Head SHA: {}\n\
         - Spec hash: {}\n\
         - Contract hash: {}\n\
         - Decisions:{}\n\
         - Criteria:{}\n\
         - Stale gates: {}\n\
         - Lessons cited: {}\n\
         - Context files:{}\n\n\
         **What is next:** {}\n\n\
         **Needed from the owner:** {}\n\n\
         **What did not run:** {}\n\n\
         **Open risks:** {}\n\n\
         Written by Kojo ({footer})\n",
        p.card,
        p.from_station,
        p.to_station,
        trim_blank(&p.what_happened),
        trim_blank(&p.why),
        p.proof,
        p.run_id,
        p.partition,
        p.base_sha,
        p.head_sha,
        p.spec_hash,
        p.contract_hash,
        rows(decisions.collect()),
        rows(criteria.collect()),
        inline(&p.stale_gates),
        inline(&p.lessons_cited),
        rows(files.collect()),
        trim_blank(&p.next),
        trim_blank(&p.needed_from_owner),
        trim_blank(&p.what_did_not_run),
        trim_blank(&p.open_risks),
    ))
}

const EM_DASH: char = '\u{2014}';

/// Blank is only space, tab, CR and LF, so Rust and TypeScript trim the same characters.
fn trim_blank(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

fn is_one_line(s: &str) -> bool {
    !s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// A link, path or id, never a sentence.
fn is_pointer(s: &str) -> bool {
    (1..=512).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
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
