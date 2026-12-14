//! Policy engine of the Proxy agent harness.
//!
//! * Deny by default: an action that no rule allows is denied.
//! * Precedence: `deny` > `require_approval` > `allow` over all matching rules.
//! * Rules come from a versioned TOML file; unknown fields are an error.
//! * Paths are canonicalized lexically ([`path`]) and checked against the file
//!   system for links ([`fs`]); network targets are parsed strictly ([`net`]).
//! * Built-in invariants that no rule can override:
//!   - an agent principal never gets `Admin` actions;
//!   - paths through symlinks, junctions or other reparse points are denied;
//!   - files with more than one hard link are denied.
//! * Every decision can be recorded as a `policy.decision` event.
//!
//! The engine decides; it does not execute. An LLM can never make the
//! decision itself: it only proposes actions that the engine evaluates.

pub mod fs;
pub mod net;
pub mod path;

use std::collections::BTreeSet;

use proxy_store::{NewEvent, Store, StoreError};
use proxy_tasks::{Principal, TaskState};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::fs::FsCheck;
use crate::net::Target;
use crate::path::{CanonPath, PathFlavor};

/// Supported version of the rules file.
pub const RULES_VERSION: u32 = 1;

/// Kind of action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Read,
    Write,
    Execute,
    Network,
    Mcp,
    Process,
    Admin,
}

impl Category {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "read" => Category::Read,
            "write" => Category::Write,
            "execute" => Category::Execute,
            "network" => Category::Network,
            "mcp" => Category::Mcp,
            "process" => Category::Process,
            "admin" => Category::Admin,
            _ => return None,
        })
    }
}

/// Effect of a rule and of a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Allow,
    RequireApproval,
    Deny,
}

/// The rules file as written by the user.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    version: u32,
    #[serde(default)]
    rule: Vec<RawRule>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    effect: Effect,
    categories: Vec<Category>,
    #[serde(default)]
    description: String,
    projects: Option<Vec<String>>,
    paths: Option<Vec<String>>,
    tools: Option<Vec<String>>,
    task_states: Option<Vec<String>>,
    hosts: Option<Vec<String>>,
    principals: Option<Vec<String>>,
}

/// Selector for principals in rules: `user`, `system`, `agent`,
/// `user:<name>` or `agent:<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PrincipalSel {
    AnyUser,
    User(String),
    System,
    AnyAgent,
    Agent(String),
}

impl PrincipalSel {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "user" => PrincipalSel::AnyUser,
            "system" => PrincipalSel::System,
            "agent" => PrincipalSel::AnyAgent,
            _ => match s.split_once(':') {
                Some(("user", n)) if !n.is_empty() => PrincipalSel::User(n.to_owned()),
                Some(("agent", n)) if !n.is_empty() => PrincipalSel::Agent(n.to_owned()),
                _ => return None,
            },
        })
    }

    fn matches(&self, p: &Principal) -> bool {
        match (self, p) {
            (PrincipalSel::AnyUser, Principal::User(_)) => true,
            (PrincipalSel::User(a), Principal::User(b)) => a == b,
            (PrincipalSel::System, Principal::System) => true,
            (PrincipalSel::AnyAgent, Principal::Agent(_)) => true,
            (PrincipalSel::Agent(a), Principal::Agent(b)) => a == b,
            _ => false,
        }
    }
}

/// A validated rule.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub effect: Effect,
    pub description: String,
    categories: BTreeSet<Category>,
    projects: Option<Vec<String>>,
    paths: Option<Vec<CanonPath>>,
    tools: Option<Vec<String>>,
    task_states: Option<Vec<TaskState>>,
    hosts: Option<Vec<Target>>,
    principals: Option<Vec<PrincipalSel>>,
}

/// Errors while loading rules.
#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("rules file is not valid TOML or has unknown fields: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("unsupported rules version {0}, expected {RULES_VERSION}")]
    Version(u32),
    #[error("rule {rule:?}: {reason}")]
    Rule { rule: String, reason: String },
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn rule_err(rule: &str, reason: impl Into<String>) -> PolicyError {
    PolicyError::Rule {
        rule: rule.to_owned(),
        reason: reason.into(),
    }
}

/// Normalizes a tool name for matching. Tool names are bare names, never
/// paths; under the Windows flavor they are case-insensitive and a trailing
/// `.exe`, `.com`, `.bat` or `.cmd` is ignored.
fn tool_key(raw: &str, flavor: PathFlavor) -> Option<String> {
    let ok = !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
        && !raw.starts_with('/')
        && !raw.ends_with('/')
        && !raw
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..");
    if !ok {
        return None;
    }
    Some(match flavor {
        PathFlavor::Posix => raw.to_owned(),
        PathFlavor::Windows => {
            let lower = raw.to_ascii_lowercase();
            [".exe", ".com", ".bat", ".cmd"]
                .iter()
                .find_map(|ext| {
                    lower
                        .strip_suffix(ext)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                })
                .unwrap_or(lower)
        }
    })
}

fn non_empty<T>(rule: &str, field: &str, v: Option<Vec<T>>) -> Result<Option<Vec<T>>, PolicyError> {
    match v {
        Some(v) if v.is_empty() => Err(rule_err(
            rule,
            format!("{field} must not be empty when present"),
        )),
        other => Ok(other),
    }
}

/// A set of validated rules for one path flavor.
#[derive(Debug, Clone)]
pub struct Policy {
    flavor: PathFlavor,
    rules: Vec<Rule>,
}

impl Policy {
    /// Parses and validates a rules file.
    pub fn from_toml(text: &str, flavor: PathFlavor) -> Result<Self, PolicyError> {
        let file: RulesFile = toml::from_str(text)?;
        if file.version != RULES_VERSION {
            return Err(PolicyError::Version(file.version));
        }
        let mut ids = BTreeSet::new();
        let mut rules = Vec::new();
        for r in file.rule {
            let id = r.id.clone();
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return Err(rule_err(&id, "id must be non-empty [A-Za-z0-9-_.]"));
            }
            if !ids.insert(id.clone()) {
                return Err(rule_err(&id, "duplicate id"));
            }
            if r.categories.is_empty() {
                return Err(rule_err(&id, "categories must not be empty"));
            }
            let paths = non_empty(&id, "paths", r.paths)?
                .map(|ps| {
                    ps.iter()
                        .map(|p| {
                            path::canonicalize(p, flavor)
                                .map_err(|e| rule_err(&id, format!("path {p:?}: {e}")))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let tools = non_empty(&id, "tools", r.tools)?
                .map(|ts| {
                    ts.iter()
                        .map(|t| {
                            tool_key(t, flavor)
                                .ok_or_else(|| rule_err(&id, format!("invalid tool {t:?}")))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let task_states = non_empty(&id, "task_states", r.task_states)?
                .map(|ss| {
                    ss.iter()
                        .map(|s| {
                            TaskState::parse(s)
                                .ok_or_else(|| rule_err(&id, format!("unknown task state {s:?}")))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let hosts = non_empty(&id, "hosts", r.hosts)?
                .map(|hs| {
                    hs.iter()
                        .map(|h| {
                            net::parse_target(h)
                                .map_err(|e| rule_err(&id, format!("host {h:?}: {e}")))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let principals = non_empty(&id, "principals", r.principals)?
                .map(|ps| {
                    ps.iter()
                        .map(|p| {
                            PrincipalSel::parse(p)
                                .ok_or_else(|| rule_err(&id, format!("invalid principal {p:?}")))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let projects = non_empty(&id, "projects", r.projects)?;
            let cats: BTreeSet<Category> = r.categories.into_iter().collect();
            if paths.is_some()
                && cats
                    .iter()
                    .any(|c| !matches!(c, Category::Read | Category::Write))
            {
                return Err(rule_err(&id, "paths only apply to read and write"));
            }
            if hosts.is_some() && cats.iter().any(|c| *c != Category::Network) {
                return Err(rule_err(&id, "hosts only apply to network"));
            }
            rules.push(Rule {
                id,
                effect: r.effect,
                description: r.description,
                categories: cats,
                projects,
                paths,
                tools,
                task_states,
                hosts,
                principals,
            });
        }
        Ok(Self { flavor, rules })
    }

    pub fn flavor(&self) -> PathFlavor {
        self.flavor
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }
}

/// An action proposed by an agent, the user or the harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub principal: Principal,
    pub category: Category,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub task_state: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    /// `host:port` for network actions.
    #[serde(default)]
    pub target: Option<String>,
}

impl Action {
    pub fn new(principal: Principal, category: Category) -> Self {
        Self {
            principal,
            category,
            project: None,
            task_id: None,
            task_state: None,
            path: None,
            tool: None,
            target: None,
        }
    }
}

/// The result of an evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub effect: Effect,
    /// Ids of all rules that matched.
    pub matched_rules: Vec<String>,
    /// Human-readable reason for the effect.
    pub reason: String,
}

impl Decision {
    fn deny(reason: impl Into<String>) -> Self {
        Self {
            effect: Effect::Deny,
            matched_rules: Vec::new(),
            reason: reason.into(),
        }
    }
}

/// Action fields after validation and normalization.
struct Normalized {
    path: Option<CanonPath>,
    tool: Option<String>,
    target: Option<Target>,
    task_state: Option<TaskState>,
}

/// The policy engine.
pub struct Engine<F: FsCheck> {
    policy: Policy,
    fs: F,
}

impl<F: FsCheck> Engine<F> {
    pub fn new(policy: Policy, fs: F) -> Self {
        Self { policy, fs }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    fn normalize(&self, a: &Action) -> Result<Normalized, String> {
        let flavor = self.policy.flavor;
        let path = a
            .path
            .as_deref()
            .map(|p| path::canonicalize(p, flavor).map_err(|e| format!("path rejected: {e}")))
            .transpose()?;
        let tool = a
            .tool
            .as_deref()
            .map(|t| tool_key(t, flavor).ok_or_else(|| format!("invalid tool name {t:?}")))
            .transpose()?;
        let target = a
            .target
            .as_deref()
            .map(|t| net::parse_target(t).map_err(|e| format!("network target rejected: {e}")))
            .transpose()?;
        let task_state = a
            .task_state
            .as_deref()
            .map(|s| TaskState::parse(s).ok_or_else(|| format!("unknown task state {s:?}")))
            .transpose()?;
        match a.category {
            Category::Read | Category::Write if path.is_none() => {
                return Err("read/write requires a path".into())
            }
            Category::Network if target.is_none() => return Err("network requires a target".into()),
            Category::Execute | Category::Mcp if tool.is_none() => {
                return Err("execute/mcp requires a tool".into())
            }
            _ => {}
        }
        if path.is_some() && !matches!(a.category, Category::Read | Category::Write) {
            return Err("a path is only valid for read/write".into());
        }
        if target.is_some() && a.category != Category::Network {
            return Err("a target is only valid for network".into());
        }
        Ok(Normalized {
            path,
            tool,
            target,
            task_state,
        })
    }

    fn rule_matches(rule: &Rule, a: &Action, n: &Normalized) -> bool {
        rule.categories.contains(&a.category)
            && rule
                .projects
                .as_ref()
                .is_none_or(|ps| a.project.as_ref().is_some_and(|p| ps.contains(p)))
            && rule.paths.as_ref().is_none_or(|roots| {
                n.path
                    .as_ref()
                    .is_some_and(|p| roots.iter().any(|r| p.starts_with(r)))
            })
            && rule
                .tools
                .as_ref()
                .is_none_or(|ts| n.tool.as_ref().is_some_and(|t| ts.contains(t)))
            && rule
                .task_states
                .as_ref()
                .is_none_or(|ss| n.task_state.is_some_and(|s| ss.contains(&s)))
            && rule
                .hosts
                .as_ref()
                .is_none_or(|hs| n.target.as_ref().is_some_and(|t| hs.contains(t)))
            && rule
                .principals
                .as_ref()
                .is_none_or(|ps| ps.iter().any(|p| p.matches(&a.principal)))
    }

    /// Evaluates an action. Never panics and never returns `Allow` by default.
    pub fn evaluate(&self, a: &Action) -> Decision {
        let n = match self.normalize(a) {
            Ok(n) => n,
            Err(reason) => return Decision::deny(reason),
        };
        if a.category == Category::Admin && matches!(a.principal, Principal::Agent(_)) {
            return Decision::deny("invariant: agents never get admin actions");
        }
        if let Some(p) = &n.path {
            match self.fs.inspect(&p.prefixes()) {
                Err(e) => return Decision::deny(format!("file system check failed: {e}")),
                Ok(info) => {
                    if let Some(link) = info.link_component {
                        return Decision::deny(format!(
                            "invariant: path goes through a link or reparse point at {link}"
                        ));
                    }
                    if let Some(c) = info.misspelled_component {
                        return Decision::deny(format!(
                            "invariant: {c} is spelled differently on disk (upper/lower case \
                             or Unicode form); give names exactly as listed"
                        ));
                    }
                    if info.hard_links.is_some_and(|n| n > 1) {
                        return Decision::deny("invariant: file has more than one hard link");
                    }
                }
            }
        }
        let matched: Vec<&Rule> = self
            .policy
            .rules
            .iter()
            .filter(|r| Self::rule_matches(r, a, &n))
            .collect();
        let ids: Vec<String> = matched.iter().map(|r| r.id.clone()).collect();
        match matched.iter().map(|r| r.effect).max() {
            None => Decision::deny("no rule allows this action (deny by default)"),
            Some(effect) => {
                let by: Vec<&str> = matched
                    .iter()
                    .filter(|r| r.effect == effect)
                    .map(|r| r.id.as_str())
                    .collect();
                Decision {
                    effect,
                    matched_rules: ids,
                    reason: format!("{effect:?} by rule(s) {}", by.join(", ")),
                }
            }
        }
    }

    /// Evaluates an action and records the decision as a `policy.decision`
    /// event in the same store as the task events.
    pub fn evaluate_and_record(
        &self,
        store: &mut Store,
        a: &Action,
    ) -> Result<Decision, PolicyError> {
        let d = self.evaluate(a);
        store.append(NewEvent::new(
            a.task_id.as_deref(),
            "policy.decision",
            decision_payload(a, &d),
        ))?;
        Ok(d)
    }
}

/// Payload of a `policy.decision` event: the action and its decision. Shared by
/// [`Engine::evaluate_and_record`] and callers that record through the task
/// manager (`TaskManager::record_policy`).
pub fn decision_payload(a: &Action, d: &Decision) -> serde_json::Value {
    json!({ "action": a, "decision": d })
}
