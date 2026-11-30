//! Gate: tolerant tool-call parser (spec §6.7).

use schemars::{schema_for, JsonSchema};
use serde::Deserialize;
use serde_json::json;
use triage_engine::agent::parser::{
    ParseOutcome, ToolCallParser, ToolSpec, MAX_ARGUMENTS_BYTES, MAX_JSON_DEPTH, MAX_JSON_KEYS,
};
use triage_engine::TriageErrorCode;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    limit: Option<u32>,
}

fn search_spec() -> ToolSpec {
    let schema = serde_json::to_value(schema_for!(SearchArgs)).expect("schema");
    ToolSpec::new("sop_search", schema)
}

fn raw_spec() -> ToolSpec {
    ToolSpec::new("raw_tool", json!({ "type": "object" }))
}

fn parser() -> ToolCallParser {
    ToolCallParser::new(vec![search_spec(), raw_spec()])
}

fn expect_call(text: &str) -> triage_engine::agent::parser::ParsedToolCall {
    match parser().parse(text).expect("parse") {
        ParseOutcome::ToolCall(call) => call,
        ParseOutcome::NoToolCall => panic!("expected a tool call in {text}"),
    }
}

#[test]
fn search_args_schema_is_the_parser_contract() {
    let args = SearchArgs {
        query: "ORA-00942".to_string(),
        limit: Some(3),
    };
    assert_eq!(args.query, "ORA-00942");
    assert_eq!(args.limit, Some(3));
    let schema = serde_json::to_value(schema_for!(SearchArgs)).expect("schema");
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
}

#[test]
fn parses_the_four_supported_shapes() {
    let openai = json!({
        "tool_calls": [{
            "id": "call_1",
            "type": "function",
            "function": {
                "name": "sop_search",
                "arguments": "{\"query\":\"ORA-00942\",\"limit\":5}"
            }
        }]
    })
    .to_string();
    let call = expect_call(&openai);
    assert_eq!(call.call.name, "sop_search");
    assert_eq!(call.call.arguments["query"], "ORA-00942");
    assert_eq!(call.call.arguments["limit"], 5);
    assert!(!call.repaired);

    let fenced = "Rencana:\n\u{60}\u{60}\u{60}json\n{\"tool\":\"sop_search\",\"arguments\":{\"query\":\"koneksi\"}}\n\u{60}\u{60}\u{60}\nSelesai.";
    let call = expect_call(fenced);
    assert_eq!(call.call.name, "sop_search");
    assert_eq!(call.call.arguments["query"], "koneksi");

    let bare = json!({ "name": "sop_search", "arguments": { "query": "srvrmgr" } }).to_string();
    let call = expect_call(&bare);
    assert_eq!(call.call.name, "sop_search");

    let xml = "<tool name=\"sop_search\">{\"query\":\"gateway\"}</tool>";
    let call = expect_call(xml);
    assert_eq!(call.call.arguments["query"], "gateway");
}

#[test]
fn xml_tool_call_block_is_parsed_and_toolbox_is_not_a_call() {
    let call = expect_call(
        "<tool_call>{\"tool\":\"sop_search\",\"arguments\":{\"query\":\"gateway\"}}</tool_call>",
    );
    assert_eq!(call.call.name, "sop_search");
    assert_eq!(call.call.arguments["query"], "gateway");
    assert!(!call.repaired);

    let repaired = expect_call(
        "<tool_call>{\"name\":\"sop_search\",\"arguments\":{\"query\":\"x\",}}</tool_call>",
    );
    assert!(repaired.repaired);

    assert_eq!(
        parser()
            .parse("<toolbox>not a tool call</toolbox>")
            .expect("parse"),
        ParseOutcome::NoToolCall
    );
    assert_eq!(
        parser().parse("<tools>index</tools>").expect("parse"),
        ParseOutcome::NoToolCall
    );
}

#[test]
fn bare_json_repair_propagates_the_repaired_flag() {
    let call = expect_call("{\"name\":\"sop_search\",\"arguments\":{\"query\":\"x\",}}");
    assert!(call.repaired);
    assert_eq!(call.call.arguments["query"], "x");

    let fenced = "\u{60}\u{60}\u{60}json\n{\"tool\":\"sop_search\",\"arguments\":{\"query\":\"y\",}}\n\u{60}\u{60}\u{60}";
    let call = expect_call(fenced);
    assert!(call.repaired);
    assert_eq!(call.call.arguments["query"], "y");
}

#[test]
fn plain_text_is_not_a_tool_call() {
    assert_eq!(
        parser()
            .parse("The SOP says to restart the gateway.")
            .expect("parse"),
        ParseOutcome::NoToolCall
    );
    assert_eq!(
        parser().parse("   ").expect("parse"),
        ParseOutcome::NoToolCall
    );
}

#[test]
fn one_repair_pass_accepts_a_trailing_comma() {
    let text = json!({
        "tool_calls": [{
            "function": {
                "name": "sop_search",
                "arguments": "{\"query\":\"ora-00942\",}"
            }
        }]
    })
    .to_string();
    let call = expect_call(&text);
    assert!(call.repaired);
    assert_eq!(call.call.arguments["query"], "ora-00942");
}

#[test]
fn invalid_arguments_never_execute() {
    let missing = json!({ "name": "sop_search", "arguments": {} }).to_string();
    let error = parser().parse(&missing).expect_err("missing required");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);
    assert!(error.message.contains("query"));

    let wrong_type =
        json!({ "name": "sop_search", "arguments": { "query": "x", "limit": "five" } }).to_string();
    let error = parser().parse(&wrong_type).expect_err("wrong type");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);

    let unknown_property =
        json!({ "name": "sop_search", "arguments": { "query": "x", "debug": true } }).to_string();
    let error = parser()
        .parse(&unknown_property)
        .expect_err("unknown property");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);

    let observation = error.to_observation("sop_search");
    assert!(!observation.ok);
    assert_eq!(
        observation.error_code,
        Some(TriageErrorCode::ToolValidationFailed)
    );
}

#[test]
fn unknown_tools_and_multiple_calls_are_refused() {
    let unknown = "<tool name=\"drop_everything\">{\"query\":\"x\"}</tool>";
    let error = parser().parse(unknown).expect_err("unknown tool");
    assert_eq!(error.code, TriageErrorCode::ToolNotAllowed);

    let two_calls = json!({
        "tool_calls": [
            { "function": { "name": "sop_search", "arguments": "{\"query\":\"a\"}" } },
            { "function": { "name": "sop_search", "arguments": "{\"query\":\"b\"}" } }
        ]
    })
    .to_string();
    let error = parser().parse(&two_calls).expect_err("two calls");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);

    let two_tags = "<tool name=\"sop_search\">{\"query\":\"a\"}</tool><tool name=\"sop_search\">{\"query\":\"b\"}</tool>";
    let error = parser().parse(two_tags).expect_err("two tags");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);
}

#[test]
fn argument_limits_are_enforced() {
    let huge = json!({
        "name": "raw_tool",
        "arguments": { "payload": "x".repeat(MAX_ARGUMENTS_BYTES + 16) }
    })
    .to_string();
    let error = parser().parse(&huge).expect_err("oversized arguments");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);
    assert!(error.message.contains("bytes"));

    let mut deep = json!({ "leaf": 1 });
    for _ in 0..MAX_JSON_DEPTH {
        deep = json!({ "nested": deep });
    }
    let text = json!({ "name": "raw_tool", "arguments": deep }).to_string();
    let error = parser().parse(&text).expect_err("too deep");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);
    assert!(error.message.contains("depth"));

    let mut wide = serde_json::Map::new();
    for index in 0..=MAX_JSON_KEYS {
        wide.insert(format!("key_{index}"), json!(index));
    }
    let text = json!({ "name": "raw_tool", "arguments": wide }).to_string();
    let error = parser().parse(&text).expect_err("too many keys");
    assert_eq!(error.code, TriageErrorCode::ToolValidationFailed);
    assert!(error.message.contains("key"));
}
