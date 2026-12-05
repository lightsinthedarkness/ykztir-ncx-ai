//! Tolerant tool-call parser (spec §6.7).
//!
//! Four wire shapes are accepted — OpenAI tool_calls, a fenced JSON block, a bare JSON
//! object and a light XML tag — and every one of them funnels into the same validation:
//! exactly one call, a JSON object of arguments, at most 8 KB, depth at most 8, at most 64
//! keys, then the tool's JSON Schema (from schemars) and the allow-list. A failure is a
//! ToolObservation, never a panic and never an executed call.

use std::fmt;

use serde_json::{Map, Value};

use crate::error::TriageErrorCode;

use super::ToolObservation;

pub const MAX_ARGUMENTS_BYTES: usize = 8 * 1024;
pub const MAX_JSON_DEPTH: usize = 8;
pub const MAX_JSON_KEYS: usize = 64;
/// One tool call per step (spec §6.7).
pub const MAX_TOOL_CALLS_PER_STEP: usize = 1;

/// One tool the parser is allowed to emit, with the schema its arguments must satisfy.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub arguments_schema: Value,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, arguments_schema: Value) -> Self {
        Self {
            name: name.into(),
            description: String::new(),
            arguments_schema,
        }
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedToolCall {
    pub call: ToolCall,
    /// True when the single allowed repair pass changed the raw argument text.
    pub repaired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParseOutcome {
    NoToolCall,
    ToolCall(ParsedToolCall),
}

/// A parser-level failure that is safe to turn into a tool observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolParseError {
    pub code: TriageErrorCode,
    pub message: String,
}

impl ToolParseError {
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: TriageErrorCode::ToolValidationFailed,
            message: message.into(),
        }
    }

    pub fn not_allowed(tool_name: &str) -> Self {
        Self {
            code: TriageErrorCode::ToolNotAllowed,
            message: format!("tool {tool_name} is not in the allow-list"),
        }
    }

    pub fn to_observation(&self, tool_name: &str) -> ToolObservation {
        ToolObservation::failure(tool_name, self.code, &self.message, false)
    }
}

impl fmt::Display for ToolParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolParseError {}

/// Parser bound to the tool allow-list of one engine instance.
#[derive(Debug, Clone, Default)]
pub struct ToolCallParser {
    specs: Vec<ToolSpec>,
}

impl ToolCallParser {
    pub fn new(specs: Vec<ToolSpec>) -> Self {
        Self { specs }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    /// Parses one model reply. Shapes that are not a tool call yield NoToolCall.
    pub fn parse(&self, response_text: &str) -> Result<ParseOutcome, ToolParseError> {
        let trimmed = response_text.trim();
        if trimmed.is_empty() {
            return Ok(ParseOutcome::NoToolCall);
        }
        if let Some(call) = self.parse_openai(trimmed)? {
            return Ok(ParseOutcome::ToolCall(call));
        }
        if let Some(call) = self.parse_xml(trimmed)? {
            return Ok(ParseOutcome::ToolCall(call));
        }
        if let Some(call) = self.parse_fenced(trimmed)? {
            return Ok(ParseOutcome::ToolCall(call));
        }
        if let Some(call) = self.parse_bare(trimmed)? {
            return Ok(ParseOutcome::ToolCall(call));
        }
        Ok(ParseOutcome::NoToolCall)
    }

    fn parse_openai(&self, text: &str) -> Result<Option<ParsedToolCall>, ToolParseError> {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Ok(None);
        };
        let calls = value.get("tool_calls").or_else(|| {
            value
                .get("message")
                .and_then(|message| message.get("tool_calls"))
        });
        let Some(calls) = calls else {
            return Ok(None);
        };
        let array = calls
            .as_array()
            .ok_or_else(|| ToolParseError::validation("tool_calls must be an array"))?;
        if array.len() > MAX_TOOL_CALLS_PER_STEP {
            return Err(ToolParseError::validation(
                "at most one tool call is allowed per step",
            ));
        }
        let Some(call) = array.first() else {
            return Ok(None);
        };
        let function = call.get("function");
        let name = function
            .and_then(|function| function.get("name"))
            .or_else(|| call.get("name"))
            .ok_or_else(|| ToolParseError::validation("tool call is missing the function name"))?;
        let name = name
            .as_str()
            .ok_or_else(|| ToolParseError::validation("tool name must be a string"))?;
        let arguments = function
            .and_then(|function| function.get("arguments"))
            .or_else(|| call.get("arguments"));
        let (arguments, repaired) = self.parse_arguments_value(arguments)?;
        self.finish(name, arguments, repaired).map(Some)
    }

    fn parse_fenced(&self, text: &str) -> Result<Option<ParsedToolCall>, ToolParseError> {
        let Some(fence_start) = text.find("\u{60}\u{60}\u{60}") else {
            return Ok(None);
        };
        let after = &text[fence_start + 3..];
        let after = after
            .strip_prefix("json")
            .or_else(|| after.strip_prefix("JSON"))
            .unwrap_or(after);
        let Some(newline) = after.find('\n') else {
            return Ok(None);
        };
        let body = &after[newline + 1..];
        let Some(fence_end) = body.find("\u{60}\u{60}\u{60}") else {
            return Ok(None);
        };
        let body = body[..fence_end].trim();
        if body.is_empty() {
            return Ok(None);
        }
        let (value, repaired) = match serde_json::from_str::<Value>(body) {
            Ok(value) => (value, false),
            Err(_) => match serde_json::from_str::<Value>(&repair_json_text(body)) {
                Ok(value) => (value, true),
                Err(_) => return Ok(None),
            },
        };
        self.parse_tool_object(&value, repaired)
    }

    fn parse_xml(&self, text: &str) -> Result<Option<ParsedToolCall>, ToolParseError> {
        let tool_call_blocks = text.matches("<tool_call>").count();
        let named_opens = named_tool_opens(text);
        let named_blocks = named_opens.len();
        if tool_call_blocks + named_blocks > MAX_TOOL_CALLS_PER_STEP
            || tool_call_blocks > MAX_TOOL_CALLS_PER_STEP
        {
            return Err(ToolParseError::validation(
                "at most one tool call is allowed per step",
            ));
        }
        if tool_call_blocks == 1 {
            let open = text
                .find("<tool_call>")
                .map(|index| index + "<tool_call>".len())
                .ok_or_else(|| ToolParseError::validation("tool_call block is malformed"))?;
            let close = text[open..]
                .find("</tool_call>")
                .map(|index| open + index)
                .ok_or_else(|| ToolParseError::validation("tool_call block is not closed"))?;
            let body = text[open..close].trim();
            let (value, repaired) = parse_json_text(body)?;
            return self
                .parse_tool_object(&value, repaired)?
                .map(Some)
                .ok_or_else(|| ToolParseError::validation("tool_call block does not name a tool"));
        }
        let Some(open) = named_opens.first().copied() else {
            return Ok(None);
        };
        let rest = &text[open..];
        let tag_end = rest
            .find('>')
            .ok_or_else(|| ToolParseError::validation("tool tag is not closed"))?;
        let tag = &rest[..tag_end];
        let name = attribute_value(tag, "name")
            .ok_or_else(|| ToolParseError::validation("tool tag is missing the name attribute"))?;
        let close = rest
            .find("</tool>")
            .ok_or_else(|| ToolParseError::validation("tool tag is not closed"))?;
        if close < tag_end {
            return Err(ToolParseError::validation("tool tag is malformed"));
        }
        let body = rest[tag_end + 1..close].trim();
        let (arguments, repaired) = parse_json_text(body)?;
        self.finish(name, arguments, repaired).map(Some)
    }

    fn parse_bare(&self, text: &str) -> Result<Option<ParsedToolCall>, ToolParseError> {
        match serde_json::from_str::<Value>(text) {
            Ok(value) => self.parse_tool_object(&value, false),
            Err(_) => match serde_json::from_str::<Value>(&repair_json_text(text)) {
                Ok(value) => self.parse_tool_object(&value, true),
                Err(_) => Ok(None),
            },
        }
    }

    fn parse_tool_object(
        &self,
        value: &Value,
        outer_repaired: bool,
    ) -> Result<Option<ParsedToolCall>, ToolParseError> {
        let Some(object) = value.as_object() else {
            return Ok(None);
        };
        let (name, arguments) = if let Some(function) = object.get("function") {
            match function.as_object() {
                Some(function) => (
                    function.get("name").or_else(|| object.get("name")),
                    function
                        .get("arguments")
                        .or_else(|| object.get("arguments")),
                ),
                None => (Some(function), object.get("arguments")),
            }
        } else if let Some(tool) = object.get("tool") {
            match tool.as_object() {
                Some(tool) => (
                    tool.get("name").or_else(|| tool.get("tool")),
                    tool.get("arguments"),
                ),
                None => (Some(tool), object.get("arguments")),
            }
        } else {
            (object.get("name"), object.get("arguments"))
        };
        let Some(name) = name else {
            return Ok(None);
        };
        let name = name
            .as_str()
            .ok_or_else(|| ToolParseError::validation("tool name must be a string"))?;
        let (arguments, arguments_repaired) = self.parse_arguments_value(arguments)?;
        self.finish(name, arguments, outer_repaired || arguments_repaired)
            .map(Some)
    }

    fn parse_arguments_value(
        &self,
        arguments: Option<&Value>,
    ) -> Result<(Value, bool), ToolParseError> {
        match arguments {
            None | Some(Value::Null) => Ok((Value::Object(Map::new()), false)),
            Some(Value::String(raw)) => parse_json_text(raw),
            Some(value) => Ok((value.clone(), false)),
        }
    }

    fn finish(
        &self,
        name: &str,
        arguments: Value,
        repaired: bool,
    ) -> Result<ParsedToolCall, ToolParseError> {
        if name.trim().is_empty() {
            return Err(ToolParseError::validation("tool name must not be empty"));
        }
        if !arguments.is_object() {
            return Err(ToolParseError::validation(
                "tool arguments must be a JSON object",
            ));
        }
        check_argument_limits(&arguments)?;
        let spec = self
            .specs
            .iter()
            .find(|spec| spec.name == name)
            .ok_or_else(|| ToolParseError::not_allowed(name))?;
        validate_against_schema(&spec.arguments_schema, &spec.arguments_schema, &arguments)
            .map_err(|message| ToolParseError::validation(format!("{name}: {message}")))?;
        Ok(ParsedToolCall {
            call: ToolCall {
                name: name.to_string(),
                arguments,
            },
            repaired,
        })
    }
}

/// Opening positions of `<tool name=...>` tags. Only a real tag boundary counts, so
/// `<toolbox>` and `<tools>` are plain text and never a tool call.
fn named_tool_opens(text: &str) -> Vec<usize> {
    const PREFIX: &str = "<tool";
    let mut opens = Vec::new();
    let mut search = 0;
    while let Some(relative) = text[search..].find(PREFIX) {
        let index = search + relative;
        let after = &text[index + PREFIX.len()..];
        if after.starts_with(' ')
            || after.starts_with('\t')
            || after.starts_with('\n')
            || after.starts_with('\r')
        {
            opens.push(index);
        }
        search = index + PREFIX.len();
    }
    opens
}

fn attribute_value<'a>(tag: &'a str, attribute: &str) -> Option<&'a str> {
    let key = format!("{attribute}=");
    let start = tag.find(&key)?;
    let rest = tag[start + key.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

fn parse_json_text(text: &str) -> Result<(Value, bool), ToolParseError> {
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(value) => Ok((value, false)),
        Err(first) => {
            let repaired = repair_json_text(text);
            match serde_json::from_str::<Value>(&repaired) {
                Ok(value) => Ok((value, true)),
                Err(_) => Err(ToolParseError::validation(format!(
                    "tool arguments are not valid JSON ({:?} at line {} column {})",
                    first.classify(),
                    first.line(),
                    first.column()
                ))),
            }
        }
    }
}

/// The single allowed repair pass: keep the outermost JSON value and drop trailing commas.
fn repair_json_text(text: &str) -> String {
    let start = text.find(['{', '[']).unwrap_or(0);
    let end = text
        .rfind(['}', ']'])
        .map(|index| index + 1)
        .unwrap_or(text.len());
    let slice = if start < end { &text[start..end] } else { text };
    let chars: Vec<char> = slice.chars().collect();
    let mut out = String::with_capacity(slice.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == ',' {
            let mut next = index + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if next < chars.len() && (chars[next] == '}' || chars[next] == ']') {
                index += 1;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

/// Public entry point for non-parser callers (the MCP registry) that must enforce the
/// same 8 KiB / depth-8 / 64-key caps before deserializing a tool payload.
pub fn validate_argument_limits(arguments: &Value) -> Result<(), ToolParseError> {
    check_argument_limits(arguments)
}

fn check_argument_limits(arguments: &Value) -> Result<(), ToolParseError> {
    let serialized = serde_json::to_string(arguments)
        .map_err(|_| ToolParseError::validation("tool arguments are not serializable"))?;
    if serialized.len() > MAX_ARGUMENTS_BYTES {
        return Err(ToolParseError::validation(format!(
            "tool arguments exceed {MAX_ARGUMENTS_BYTES} bytes"
        )));
    }
    if json_depth(arguments) > MAX_JSON_DEPTH {
        return Err(ToolParseError::validation(format!(
            "tool arguments exceed the JSON depth limit of {MAX_JSON_DEPTH}"
        )));
    }
    if count_keys(arguments) > MAX_JSON_KEYS {
        return Err(ToolParseError::validation(format!(
            "tool arguments exceed the {MAX_JSON_KEYS} key limit"
        )));
    }
    Ok(())
}

fn json_depth(value: &Value) -> usize {
    match value {
        Value::Object(map) => 1 + map.values().map(json_depth).max().unwrap_or(0),
        Value::Array(array) => 1 + array.iter().map(json_depth).max().unwrap_or(0),
        _ => 1,
    }
}

fn count_keys(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.len() + map.values().map(count_keys).sum::<usize>(),
        Value::Array(array) => array.iter().map(count_keys).sum(),
        _ => 0,
    }
}

fn type_matches(expected: &Value, value: &Value) -> bool {
    match expected {
        Value::String(name) => single_type_matches(name, value),
        Value::Array(names) => names
            .iter()
            .filter_map(Value::as_str)
            .any(|name| single_type_matches(name, value)),
        _ => true,
    }
}

fn single_type_matches(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn resolve_ref<'a>(root: &'a Value, mut schema: &'a Value) -> Result<&'a Value, String> {
    for _ in 0..MAX_JSON_DEPTH {
        let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
            return Ok(schema);
        };
        let path = reference
            .strip_prefix("#/")
            .ok_or_else(|| "unsupported $ref target".to_string())?;
        let mut node = root;
        for part in path.split('/') {
            node = node
                .get(part)
                .ok_or_else(|| "unresolvable $ref target".to_string())?;
        }
        schema = node;
    }
    Err("$ref chain is too deep".to_string())
}

fn validate_against_schema(root: &Value, schema: &Value, value: &Value) -> Result<(), String> {
    let schema = resolve_ref(root, schema)?;
    for combinator in ["anyOf", "oneOf"] {
        if let Some(options) = schema.get(combinator).and_then(Value::as_array) {
            let matched = options
                .iter()
                .any(|option| validate_against_schema(root, option, value).is_ok());
            if !matched {
                return Err(format!("value does not satisfy {combinator}"));
            }
        }
    }
    if let Some(constant) = schema.get("const") {
        if constant != value {
            return Err("value does not match const".to_string());
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            return Err("value is not one of the allowed enum values".to_string());
        }
    }
    if let Some(expected) = schema.get("type") {
        if !type_matches(expected, value) {
            return Err("value has the wrong JSON type".to_string());
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for key in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(key) {
                    return Err(format!("missing required property {key}"));
                }
            }
        }
        let properties = schema.get("properties").and_then(Value::as_object);
        if let Some(properties) = properties {
            for (key, subschema) in properties {
                if let Some(field) = object.get(key) {
                    validate_against_schema(root, subschema, field)?;
                }
            }
        }
        match schema.get("additionalProperties") {
            Some(Value::Bool(false)) => {
                for key in object.keys() {
                    let known = properties
                        .map(|properties| properties.contains_key(key))
                        .unwrap_or(false);
                    if !known {
                        return Err(format!("unknown property {key}"));
                    }
                }
            }
            Some(additional @ Value::Object(_)) => {
                for (key, field) in object {
                    let known = properties
                        .map(|properties| properties.contains_key(key))
                        .unwrap_or(false);
                    if !known {
                        validate_against_schema(root, additional, field)?;
                    }
                }
            }
            _ => {}
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), value.as_array()) {
        for field in array {
            validate_against_schema(root, items, field)?;
        }
    }
    Ok(())
}
