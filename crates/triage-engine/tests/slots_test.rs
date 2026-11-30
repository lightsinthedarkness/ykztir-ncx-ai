use schemars::schema_for;
use sop_core::SopSegment;

use triage_engine::state::slots::{
    Environment, SlotName, SlotPatch, TriageSlots, MAX_COMPONENT_CHARS, MAX_SYMPTOM_CHARS,
    MIN_SYMPTOM_CHARS,
};

fn patch_with_symptom(symptom: &str) -> SlotPatch {
    SlotPatch {
        segment: Some(SopSegment::Ebis),
        environment: Some(Environment::Prod),
        symptom: Some(symptom.to_string()),
        component: None,
        has_log_paste: false,
    }
}

#[test]
fn slots_start_empty_and_report_missing_fields_in_order() {
    let mut slots = TriageSlots::new();
    let missing = slots.missing();
    assert_eq!(
        missing,
        vec![SlotName::Segment, SlotName::Environment, SlotName::Symptom]
    );
    assert!(!slots.is_complete());
    assert_eq!(SlotName::Segment.as_str(), "segment");

    assert!(slots.apply(&SlotPatch {
        segment: Some(SopSegment::Retail),
        environment: Some(Environment::Cons),
        symptom: Some("kartu retail tidak bisa dibuka".to_string()),
        component: Some("workflow".to_string()),
        has_log_paste: true,
    }));
    assert!(slots.is_complete());
    assert!(slots.has_log_paste);
    assert_eq!(slots.component.as_deref(), Some("workflow"));
    assert!(slots.missing().is_empty());

    // Re-applying the same patch reports "unchanged".
    assert!(!slots.apply(&SlotPatch {
        segment: Some(SopSegment::Retail),
        environment: Some(Environment::Cons),
        symptom: Some("kartu retail tidak bisa dibuka".to_string()),
        component: Some("workflow".to_string()),
        has_log_paste: true,
    }));
}

#[test]
fn symptom_must_reach_the_minimum_length() {
    let mut slots = TriageSlots::new();
    let too_short = "error".to_string();
    assert!(too_short.chars().count() < MIN_SYMPTOM_CHARS);
    // The patch also carries segment/environment, so only the symptom is asserted here.
    slots.apply(&patch_with_symptom(&too_short));
    assert_eq!(slots.symptom, None, "a too-short symptom must be ignored");
    assert!(
        slots.missing().contains(&SlotName::Symptom),
        "a rejected symptom must stay missing"
    );

    let just_enough = "e".repeat(MIN_SYMPTOM_CHARS);
    assert!(slots.apply(&patch_with_symptom(&just_enough)));
    assert_eq!(slots.symptom.as_deref(), Some(just_enough.as_str()));
}

#[test]
fn symptom_and_component_are_scrubbed_and_length_capped() {
    let mut slots = TriageSlots::new();
    slots.apply(&patch_with_symptom(
        "login gagal, password=sup3rsecret dan -storepass rahasia123",
    ));
    let symptom = slots.symptom.clone().expect("symptom");
    assert!(!symptom.contains("sup3rsecret"), "{symptom}");
    assert!(!symptom.contains("rahasia123"), "{symptom}");
    assert!(symptom.contains("REDACTED"), "{symptom}");

    let long_symptom = "x".repeat(MAX_SYMPTOM_CHARS + 10);
    assert!(long_symptom.chars().count() > MAX_SYMPTOM_CHARS);
    assert!(!slots.apply(&patch_with_symptom(&long_symptom)));

    let mut component_slots = TriageSlots::new();
    let long_component = "c".repeat(MAX_COMPONENT_CHARS + 1);
    assert!(!component_slots.apply(&SlotPatch {
        component: Some(long_component),
        ..SlotPatch::default()
    }));
    assert_eq!(component_slots.component, None);
}

#[test]
fn slots_and_patches_round_trip_and_reject_unknown_fields() {
    let slots = TriageSlots {
        segment: Some(SopSegment::Wibs),
        environment: Some(Environment::Sit),
        symptom: Some("order wibs gagal submit".to_string()),
        component: None,
        has_log_paste: false,
    };
    let json = serde_json::to_value(&slots).expect("serialize");
    let back: TriageSlots = serde_json::from_value(json.clone()).expect("deserialize");
    assert_eq!(back, slots);

    let mut with_unknown = json.clone();
    with_unknown["stage"] = serde_json::json!("VERDICT");
    assert!(serde_json::from_value::<TriageSlots>(with_unknown).is_err());

    let patch = SlotPatch {
        segment: Some(SopSegment::General),
        ..SlotPatch::default()
    };
    let patch_json = serde_json::to_value(&patch).expect("serialize patch");
    let patch_back: SlotPatch = serde_json::from_value(patch_json).expect("deserialize patch");
    assert_eq!(patch_back, patch);
    assert!(serde_json::from_value::<SlotPatch>(serde_json::json!({"unknown": 1})).is_err());
}

#[test]
fn slot_schemas_are_generated() {
    for schema in [
        serde_json::to_value(schema_for!(TriageSlots)).expect("schema"),
        serde_json::to_value(schema_for!(SlotPatch)).expect("schema"),
        serde_json::to_value(schema_for!(Environment)).expect("schema"),
        serde_json::to_value(schema_for!(SlotName)).expect("schema"),
    ] {
        assert!(schema.is_object());
    }
}
