//! Triage slots and their completeness rules (spec §5.3).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::SopSegment;

/// Minimum length of `symptom` after scrubbing before ANALYZE may run.
pub const MIN_SYMPTOM_CHARS: usize = 8;
pub const MAX_SYMPTOM_CHARS: usize = 4_000;
pub const MAX_COMPONENT_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Prod,
    Cons,
    Sit,
}

impl Environment {
    pub fn as_str(self) -> &'static str {
        match self {
            Environment::Prod => "prod",
            Environment::Cons => "cons",
            Environment::Sit => "sit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "prod" | "production" | "prd" => Some(Environment::Prod),
            "cons" | "consolidation" | "conso" => Some(Environment::Cons),
            "sit" | "uat" => Some(Environment::Sit),
            _ => None,
        }
    }
}

impl std::fmt::Display for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlotName {
    Segment,
    Environment,
    Symptom,
}

impl SlotName {
    pub fn as_str(self) -> &'static str {
        match self {
            SlotName::Segment => "segment",
            SlotName::Environment => "environment",
            SlotName::Symptom => "symptom",
        }
    }
}

/// Partial slot update produced by a router or by the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SlotPatch {
    pub segment: Option<SopSegment>,
    pub environment: Option<Environment>,
    pub symptom: Option<String>,
    pub component: Option<String>,
    pub has_log_paste: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriageSlots {
    pub segment: Option<SopSegment>,
    pub environment: Option<Environment>,
    pub symptom: Option<String>,
    pub component: Option<String>,
    pub has_log_paste: bool,
}

fn normalize_text(raw: &str, max_chars: usize) -> Option<String> {
    let scrubbed = sop_core::scrub_secrets(raw);
    let trimmed = scrubbed.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars {
        return None;
    }
    Some(trimmed.to_string())
}

impl TriageSlots {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies a router patch. Symptom text must survive scrubbing with at least
    /// `MIN_SYMPTOM_CHARS` characters, otherwise it is ignored.
    pub fn apply(&mut self, patch: &SlotPatch) -> bool {
        let mut changed = false;
        if let Some(segment) = patch.segment {
            if self.segment != Some(segment) {
                self.segment = Some(segment);
                changed = true;
            }
        }
        if let Some(environment) = patch.environment {
            if self.environment != Some(environment) {
                self.environment = Some(environment);
                changed = true;
            }
        }
        if let Some(component) = patch.component.as_deref() {
            if let Some(component) = normalize_text(component, MAX_COMPONENT_CHARS) {
                if self.component.as_deref() != Some(component.as_str()) {
                    self.component = Some(component);
                    changed = true;
                }
            }
        }
        if let Some(symptom) = patch.symptom.as_deref() {
            if let Some(symptom) = normalize_text(symptom, MAX_SYMPTOM_CHARS) {
                if symptom.chars().count() >= MIN_SYMPTOM_CHARS
                    && self.symptom.as_deref() != Some(symptom.as_str())
                {
                    self.symptom = Some(symptom);
                    changed = true;
                }
            }
        }
        if patch.has_log_paste && !self.has_log_paste {
            self.has_log_paste = true;
            changed = true;
        }
        changed
    }

    pub fn missing(&self) -> Vec<SlotName> {
        let mut missing = Vec::new();
        if self.segment.is_none() {
            missing.push(SlotName::Segment);
        }
        // Environment (Prod / Cons / SIT / UAT) is optional context metadata:
        // record it whenever provided, but never block SOP retrieval on it.
        let symptom_ok = self
            .symptom
            .as_deref()
            .map(|symptom| symptom.trim().chars().count() >= MIN_SYMPTOM_CHARS)
            .unwrap_or(false);
        if !symptom_ok {
            missing.push(SlotName::Symptom);
        }
        missing
    }

    pub fn is_complete(&self) -> bool {
        self.missing().is_empty()
    }
}
