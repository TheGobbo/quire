use std::sync::Arc;

use schemars::JsonSchema;
use serde_json::{Map, Value};

use quire_core::error::{RangeViolation, SessionError};
use quire_core::model::format_f64_compact;

use super::McpToolError;
use super::schema::schema_for_validation;

fn cached_validation_schema<T: JsonSchema + 'static>() -> Arc<Value> {
    use std::any::TypeId;
    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};

    static CACHE: OnceLock<RwLock<HashMap<TypeId, Arc<Value>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let key = TypeId::of::<T>();
    if let Ok(guard) = cache.read()
        && let Some(schema) = guard.get(&key)
    {
        return Arc::clone(schema);
    }
    let built = Arc::new(schema_for_validation::<T>());
    if let Ok(mut guard) = cache.write() {
        guard.insert(key, Arc::clone(&built));
    }
    built
}

pub(super) fn parse_args<T: serde::de::DeserializeOwned + JsonSchema + 'static>(
    args: &Value,
) -> Result<T, McpToolError> {
    if !args.is_object() {
        return Err(McpToolError::invalid_input(
            "arguments must be a JSON object",
        ));
    }
    let schema = cached_validation_schema::<T>();
    validate_json_against_schema(args, &schema, "")?;
    T::deserialize(args)
        .map_err(|e| McpToolError::invalid_input(sanitize_serde_error(&e.to_string())))
}

/// Validates a JSON value against `T`'s closed MCP validation schema and deserializes it, for
/// HTTP routes that accept the same typed payloads. Returns the full structured error on failure.
pub(crate) fn parse_validated_json<T: serde::de::DeserializeOwned + JsonSchema + 'static>(
    value: &Value,
) -> Result<T, Box<super::McpStructuredError>> {
    parse_args(value).map_err(|e| e.structured)
}

fn join_arg_path(base: &str, segment: &str) -> String {
    if base.is_empty() {
        segment.to_string()
    } else {
        format!("{base}.{segment}")
    }
}

fn format_arg_error(path: &str, detail: &str) -> McpToolError {
    McpToolError::invalid_input(if path.is_empty() {
        format!("invalid arguments: {detail}")
    } else {
        format!("invalid argument '{path}': {detail}")
    })
}

fn format_json_number_compact(num: &serde_json::Number) -> String {
    if let Some(u) = num.as_u64() {
        u.to_string()
    } else if let Some(i) = num.as_i64() {
        i.to_string()
    } else if let Some(f) = num.as_f64() {
        format_f64_compact(f)
    } else {
        num.to_string()
    }
}

fn format_json_scalar_compact(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => format_json_number_compact(n),
        Value::String(s) => {
            const MAX_LEN: usize = 48;
            if s.chars().count() > MAX_LEN {
                let prefix: String = s.chars().take(MAX_LEN).collect();
                format!("\"{prefix}...\"")
            } else {
                serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
            }
        }
        Value::Array(_) => "array".to_string(),
        Value::Object(_) => "object".to_string(),
    }
}

fn describe_json_value_type(val: &Value, include_number_value: bool) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(_) => "boolean".to_string(),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "integer".to_string()
            } else if include_number_value {
                format!("number ({})", format_json_number_compact(n))
            } else {
                "number".to_string()
            }
        }
        Value::String(_) => "string".to_string(),
        Value::Array(_) => "array".to_string(),
        Value::Object(_) => "object".to_string(),
    }
}

fn format_expected_types(allowed: &[&str]) -> String {
    let non_null: Vec<&str> = allowed.iter().copied().filter(|&t| t != "null").collect();
    if non_null.is_empty() {
        "null".to_string()
    } else {
        non_null.join(" or ")
    }
}

fn json_matches_type(val: &Value, ty: &str) -> bool {
    match ty {
        "null" => val.is_null(),
        "boolean" => val.is_boolean(),
        "integer" => matches!(val, Value::Number(n) if n.is_i64() || n.is_u64()),
        "number" => val.is_number(),
        "string" => val.is_string(),
        "array" => val.is_array(),
        "object" => val.is_object(),
        _ => true,
    }
}

fn compare_json_numbers(
    a: &serde_json::Number,
    b: &serde_json::Number,
) -> Option<std::cmp::Ordering> {
    if let (Some(au), Some(bu)) = (a.as_u64(), b.as_u64()) {
        return Some(au.cmp(&bu));
    }
    if let (Some(ai), Some(bi)) = (a.as_i64(), b.as_i64()) {
        return Some(ai.cmp(&bi));
    }
    if a.is_i64() && !a.is_u64() && b.is_u64() {
        return Some(std::cmp::Ordering::Less);
    }
    if a.is_u64() && b.is_i64() && !b.is_u64() {
        return Some(std::cmp::Ordering::Greater);
    }
    let af = a.as_f64()?;
    let bf = b.as_f64()?;
    af.partial_cmp(&bf)
}

fn validate_number_bounds(
    num: &serde_json::Number,
    schema_obj: &Map<String, Value>,
    path: &str,
) -> Result<(), McpToolError> {
    let min_num = schema_obj.get("minimum").and_then(Value::as_number);
    let max_num = schema_obj.get("maximum").and_then(Value::as_number);
    let below_min = min_num.is_some_and(|lo| {
        compare_json_numbers(num, lo).is_none_or(|ord| ord == std::cmp::Ordering::Less)
    });
    let above_max = max_num.is_some_and(|hi| {
        compare_json_numbers(num, hi).is_none_or(|ord| ord == std::cmp::Ordering::Greater)
    });
    if below_min || above_max {
        if let (Some(min), Some(max), Some(got)) = (
            min_num.and_then(serde_json::Number::as_f64),
            max_num.and_then(serde_json::Number::as_f64),
            num.as_f64(),
        ) {
            return Err(range_error(path, min, max, got));
        }
        let got = format_json_number_compact(num);
        let detail = match (min_num, max_num) {
            (Some(lo), None) => format!(
                "must be at least {} (got {got})",
                format_json_number_compact(lo)
            ),
            (None, Some(hi)) => format!(
                "must be at most {} (got {got})",
                format_json_number_compact(hi)
            ),
            _ => format!("out of range (got {got})"),
        };
        return Err(format_arg_error(path, &detail));
    }

    if let Some(ex_lo) = schema_obj
        .get("exclusiveMinimum")
        .and_then(Value::as_number)
        && compare_json_numbers(num, ex_lo).is_none_or(|ord| ord != std::cmp::Ordering::Greater)
    {
        return Err(format_arg_error(
            path,
            &format!(
                "must be greater than {} (got {})",
                format_json_number_compact(ex_lo),
                format_json_number_compact(num)
            ),
        ));
    }
    if let Some(ex_hi) = schema_obj
        .get("exclusiveMaximum")
        .and_then(Value::as_number)
        && compare_json_numbers(num, ex_hi).is_none_or(|ord| ord != std::cmp::Ordering::Less)
    {
        return Err(format_arg_error(
            path,
            &format!(
                "must be less than {} (got {})",
                format_json_number_compact(ex_hi),
                format_json_number_compact(num)
            ),
        ));
    }

    if let Some(fmt) = schema_obj.get("format").and_then(Value::as_str) {
        let fmt_max: Option<u64> = match fmt {
            "uint8" => Some(u64::from(u8::MAX)),
            "uint16" => Some(u64::from(u16::MAX)),
            "uint32" => Some(u64::from(u32::MAX)),
            "uint" => Some(usize::MAX as u64),
            _ => None,
        };
        if let Some(hi) = fmt_max
            && num.as_u64().is_none_or(|v| v > hi)
        {
            let lo = min_num.and_then(serde_json::Number::as_f64).unwrap_or(0.0);
            let mut err = range_error(path, lo, hi as f64, num.as_f64().unwrap_or(f64::NAN));
            // Format maxima pass 1e9, where the range's own text turns exponential; keep the
            // English message in exact integers.
            let lo_str = min_num
                .map(format_json_number_compact)
                .unwrap_or_else(|| "0".to_string());
            let got = format_json_number_compact(num);
            err.structured.message = format_arg_error(
                path,
                &format!("must be between {lo_str} and {hi} (got {got})"),
            )
            .structured
            .message;
            return Err(err);
        }
    }
    Ok(())
}

/// A two-sided schema or integer-format range rejection, typed like the core's own range errors so every adapter
/// phrases it the same way. The schema carries no unit, so `unit` stays empty.
fn range_error(path: &str, min: f64, max: f64, got: f64) -> McpToolError {
    McpToolError::from_session(SessionError::OutOfRange(RangeViolation {
        field: path.to_string(),
        min,
        max,
        unit: None,
        got,
    }))
}

fn match_pattern_property<'a>(
    key: &str,
    pat_props: &'a Map<String, Value>,
    reject_unmatched: bool,
    child_path: &str,
) -> Result<Option<&'a Value>, McpToolError> {
    for (pattern, subschema) in pat_props {
        let matched = match pattern.as_str() {
            "^[0-9]+$" | r"^\d+$" => {
                if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
                    if key.parse::<u32>().is_err() {
                        return Err(format_arg_error(child_path, "integer key out of range"));
                    }
                    true
                } else {
                    false
                }
            }
            "^-?[0-9]+$" => {
                let digits = key.strip_prefix('-').unwrap_or(key);
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }
            "^.$" => key.chars().count() == 1,
            _ => true,
        };
        if matched {
            return Ok(Some(subschema));
        }
    }
    if reject_unmatched {
        if pat_props.contains_key("^[0-9]+$") || pat_props.contains_key(r"^\d+$") {
            return Err(format_arg_error(
                child_path,
                "key must be a non-negative integer",
            ));
        }
        if pat_props.contains_key("^.$") {
            return Err(format_arg_error(
                child_path,
                "key must be a single character",
            ));
        }
    }
    Ok(None)
}

fn validate_property_name(
    key: &str,
    prop_names: &Map<String, Value>,
    child_path: &str,
) -> Result<(), McpToolError> {
    let char_len = key.chars().count() as u64;
    let min_len = prop_names.get("minLength").and_then(Value::as_u64);
    let max_len = prop_names.get("maxLength").and_then(Value::as_u64);
    if let (Some(1), Some(1)) = (min_len, max_len)
        && char_len != 1
    {
        return Err(format_arg_error(
            child_path,
            "key must be a single character",
        ));
    }
    if let Some(lo) = min_len
        && char_len < lo
    {
        return Err(format_arg_error(
            child_path,
            &format!("key must be at least {lo} character(s)"),
        ));
    }
    if let Some(hi) = max_len
        && char_len > hi
    {
        return Err(format_arg_error(
            child_path,
            &format!("key must be at most {hi} character(s)"),
        ));
    }
    Ok(())
}

fn extract_tagged_object_variants(variants: &[Value]) -> Option<(&str, Vec<(&str, &Value)>)> {
    let objects: Vec<&Map<String, Value>> = variants
        .iter()
        .map(Value::as_object)
        .collect::<Option<Vec<_>>>()?;
    if objects.is_empty()
        || objects.iter().any(|o| {
            o.get("type").and_then(Value::as_str) != Some("object")
                || !o.get("properties").is_some_and(Value::is_object)
        })
    {
        return None;
    }

    let first_props = objects[0].get("properties")?.as_object()?;
    let tag_key = first_props.keys().find(|k| {
        objects.iter().all(|o| {
            o.get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get(*k))
                .and_then(Value::as_object)
                .is_some_and(|prop| {
                    prop.get("type").and_then(Value::as_str) == Some("string")
                        && prop
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.len() == 1 && a[0].is_string())
                })
        })
    })?;

    let mut out = Vec::with_capacity(variants.len());
    for (variant, obj) in variants.iter().zip(objects.iter()) {
        let tag_val = obj
            .get("properties")?
            .as_object()?
            .get(tag_key)?
            .get("enum")?
            .as_array()?
            .first()?
            .as_str()?;
        out.push((tag_val, variant));
    }
    Some((tag_key.as_str(), out))
}

fn validate_json_against_schema(
    value: &Value,
    schema: &Value,
    path: &str,
) -> Result<(), McpToolError> {
    let Some(schema_obj) = schema.as_object() else {
        return Ok(());
    };

    // Unwrap nullable 2-branch `anyOf` (retained in validation mode for `Option<tagged oneOf>`).
    if let Some(Value::Array(branches)) = schema_obj.get("anyOf")
        && branches.len() == 2
    {
        let is_null_branch = |v: &Value| {
            v.as_object().is_some_and(|o| {
                o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("null")
            })
        };
        let inner = if is_null_branch(&branches[0]) {
            Some(&branches[1])
        } else if is_null_branch(&branches[1]) {
            Some(&branches[0])
        } else {
            None
        };
        if let Some(inner_schema) = inner {
            if value.is_null() {
                return Ok(());
            }
            return validate_json_against_schema(value, inner_schema, path);
        }
    }

    // Validate tagged-object `oneOf` unions (e.g. `DropCapStyle`) against the selected variant.
    if let Some(Value::Array(variants)) = schema_obj.get("oneOf")
        && let Some((tag_key, variant_entries)) = extract_tagged_object_variants(variants)
    {
        let Some(obj) = value.as_object() else {
            return Err(format_arg_error(
                path,
                &format!(
                    "expected object, got {}",
                    describe_json_value_type(value, false)
                ),
            ));
        };
        let tag_path = join_arg_path(path, tag_key);
        let Some(tag_val) = obj.get(tag_key) else {
            return Err(McpToolError::invalid_input(format!(
                "missing required argument '{tag_path}'"
            )));
        };
        let Some(tag_str) = tag_val.as_str() else {
            return Err(format_arg_error(
                &tag_path,
                &format!(
                    "expected string, got {}",
                    describe_json_value_type(tag_val, false)
                ),
            ));
        };
        if let Some((_, matched_variant)) = variant_entries.iter().find(|(tag, _)| *tag == tag_str)
        {
            return validate_json_against_schema(value, matched_variant, path);
        }
        let allowed: Vec<String> = variant_entries
            .iter()
            .map(|(tag, _)| format_json_scalar_compact(&Value::String((*tag).to_string())))
            .collect();
        return Err(format_arg_error(
            &tag_path,
            &format!(
                "expected one of {}, got {}",
                allowed.join(", "),
                format_json_scalar_compact(tag_val)
            ),
        ));
    }

    if let Some(type_val) = schema_obj.get("type") {
        let allowed_types: Vec<&str> = match type_val {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !allowed_types.is_empty() {
            if value.is_null() {
                if allowed_types.contains(&"null") {
                    return Ok(());
                }
                return Err(format_arg_error(
                    path,
                    &format!(
                        "expected {}, got null",
                        format_expected_types(&allowed_types)
                    ),
                ));
            }
            if !allowed_types.iter().any(|&ty| json_matches_type(value, ty)) {
                let expects_integer =
                    allowed_types.contains(&"integer") && !allowed_types.contains(&"number");
                return Err(format_arg_error(
                    path,
                    &format!(
                        "expected {}, got {}",
                        format_expected_types(&allowed_types),
                        describe_json_value_type(value, expects_integer)
                    ),
                ));
            }
        }
    }

    if let Some(Value::Array(enum_vals)) = schema_obj.get("enum")
        && !enum_vals.iter().any(|allowed| allowed == value)
    {
        let allowed: Vec<String> = enum_vals
            .iter()
            .filter(|v| !v.is_null())
            .map(format_json_scalar_compact)
            .collect();
        return Err(format_arg_error(
            path,
            &format!(
                "expected one of {}, got {}",
                allowed.join(", "),
                format_json_scalar_compact(value)
            ),
        ));
    }

    if let Value::Number(num) = value {
        validate_number_bounds(num, schema_obj, path)?;
    }

    if let Value::String(s) = value {
        let char_len = s.chars().count() as u64;
        let min_len = schema_obj.get("minLength").and_then(Value::as_u64);
        let max_len = schema_obj.get("maxLength").and_then(Value::as_u64);
        if let (Some(1), Some(1)) = (min_len, max_len)
            && char_len != 1
        {
            return Err(format_arg_error(
                path,
                &format!("expected a single character, got string of length {char_len}"),
            ));
        }
    }

    if let Value::Array(arr) = value {
        let min_items = schema_obj.get("minItems").and_then(Value::as_u64);
        let max_items = schema_obj.get("maxItems").and_then(Value::as_u64);
        let len = arr.len() as u64;
        if let (Some(lo), Some(hi)) = (min_items, max_items)
            && (len < lo || len > hi)
        {
            return Err(format_arg_error(
                path,
                &format!("must contain between {lo} and {hi} items (got {len})"),
            ));
        } else if let Some(lo) = min_items
            && len < lo
        {
            return Err(format_arg_error(
                path,
                &format!("must contain at least {lo} item(s) (got {len})"),
            ));
        } else if let Some(hi) = max_items
            && len > hi
        {
            return Err(format_arg_error(
                path,
                &format!("must contain at most {hi} item(s) (got {len})"),
            ));
        }
        if let Some(items_schema) = schema_obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                let item_path = if path.is_empty() {
                    format!("[{idx}]")
                } else {
                    format!("{path}[{idx}]")
                };
                validate_json_against_schema(item, items_schema, &item_path)?;
            }
        }
    }

    if let Value::Object(obj) = value {
        if let Some(Value::Array(required)) = schema_obj.get("required") {
            for req in required {
                if let Some(req_key) = req.as_str()
                    && !obj.contains_key(req_key)
                {
                    return Err(McpToolError::invalid_input(format!(
                        "missing required argument '{}'",
                        join_arg_path(path, req_key)
                    )));
                }
            }
        }

        let props = schema_obj.get("properties").and_then(Value::as_object);
        let pat_props = schema_obj
            .get("patternProperties")
            .and_then(Value::as_object);
        let add_props = schema_obj.get("additionalProperties");
        let prop_names = schema_obj.get("propertyNames").and_then(Value::as_object);
        let reject_additional = add_props == Some(&Value::Bool(false));

        for (k, v) in obj {
            let child_path = join_arg_path(path, k);
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_json_against_schema(v, prop_schema, &child_path)?;
                continue;
            }
            if let Some(pp) = pat_props
                && let Some(val_schema) =
                    match_pattern_property(k, pp, reject_additional, &child_path)?
            {
                validate_json_against_schema(v, val_schema, &child_path)?;
                continue;
            }
            if let Some(pn) = prop_names {
                validate_property_name(k, pn, &child_path)?;
            }
            match add_props {
                Some(Value::Bool(false)) => {
                    return Err(McpToolError::invalid_input(format!(
                        "unknown argument '{child_path}'"
                    )));
                }
                Some(add_schema @ Value::Object(_)) => {
                    validate_json_against_schema(v, add_schema, &child_path)?;
                }
                _ => {}
            }
        }
    }

    Ok(())
}

/// Defense-in-depth fallback sanitizer so raw serde errors never expose Rust type/struct names
/// or 300-digit float expansions if a payload slips past schema validation.
pub(super) fn sanitize_serde_error(raw: &str) -> String {
    let mut out = compact_long_numeric_tokens(raw);

    // Strip Rust nominal type phrases (`expected struct Foo with N elements`, `tuple struct Foo`,
    // `newtype struct Foo`, `internally tagged enum Foo`).
    for (prefix, replacement) in [
        ("expected struct ", "expected object"),
        ("expected tuple struct ", "expected value"),
        ("expected newtype struct ", "expected value"),
        ("tuple struct ", "value"),
        ("newtype struct ", "value"),
        ("internally tagged enum ", "tagged object"),
    ] {
        while let Some(idx) = out.find(prefix) {
            let rest = &out[idx + prefix.len()..];
            let name_end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            let after_name = &rest[name_end..];
            let mut total_consumed = prefix.len() + name_end;
            if let Some(after_with) = after_name.strip_prefix(" with ") {
                let digits_len = after_with
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let after_digits = &after_with[digits_len..];
                if digits_len > 0 {
                    if after_digits.starts_with(" elements") {
                        total_consumed += " with ".len() + digits_len + " elements".len();
                    } else if after_digits.starts_with(" element") {
                        total_consumed += " with ".len() + digits_len + " element".len();
                    }
                }
            }
            out.replace_range(idx..idx + total_consumed, replacement);
        }
    }

    for (rust_ty, json_ty) in [
        ("usize", "integer"),
        ("isize", "integer"),
        ("u128", "integer"),
        ("i128", "integer"),
        ("u64", "integer"),
        ("i64", "integer"),
        ("u32", "integer"),
        ("i32", "integer"),
        ("u16", "integer"),
        ("i16", "integer"),
        ("u8", "integer"),
        ("i8", "integer"),
        ("f64", "number"),
        ("f32", "number"),
    ] {
        out = replace_whole_word(&out, rust_ty, json_ty);
    }

    out = out.replace("expected a character", "expected a single character");
    if let Some(pos) = out.rfind(" at line ") {
        out.truncate(pos);
    }
    const MAX_CHARS: usize = 200;
    if out.chars().count() > MAX_CHARS {
        let prefix: String = out.chars().take(MAX_CHARS - 3).collect();
        format!("{prefix}...")
    } else {
        out
    }
}

fn compact_long_numeric_tokens(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len().min(256));
    let mut i = 0;
    while i < bytes.len() {
        let is_neg = bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        if bytes[i].is_ascii_digit() || is_neg {
            let start = i;
            if is_neg {
                i += 1;
            }
            let int_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let int_digits = i - int_start;
            let mut frac_digits = 0;
            if i < bytes.len()
                && bytes[i] == b'.'
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
            {
                i += 1;
                let frac_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                frac_digits = i - frac_start;
            }
            let tok = &s[start..i];
            if int_digits >= 12 || frac_digits >= 12 {
                if let Ok(v) = tok.parse::<f64>() {
                    out.push_str(&format_f64_compact(v));
                } else {
                    out.push_str("<number>");
                }
            } else {
                out.push_str(tok);
            }
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn replace_whole_word(s: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let mut prev_is_ident = false;
    while let Some(pos) = rest.find(needle) {
        let before = &rest[..pos];
        let before_ident = before
            .chars()
            .next_back()
            .map(|c| c.is_ascii_alphanumeric() || c == '_')
            .unwrap_or(prev_is_ident);
        let after = &rest[pos + needle.len()..];
        let after_ident = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(before);
        if !before_ident && !after_ident {
            out.push_str(replacement);
            prev_is_ident = replacement
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        } else {
            out.push_str(needle);
            prev_is_ident = needle
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}
