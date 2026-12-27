//! Strict JSON parsing and duplicate-key rejection shared across Native (HTTP/MCP) and Browser
//! WASM adapters so both runtimes enforce identical object/map key semantics (including inside
//! `BTreeMap` fields such as `chapter_overrides`, where standard Serde overwrites earlier keys).

use std::collections::HashSet;
use std::fmt;

use serde::de::{Deserialize, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// Parses a JSON byte slice into a `serde_json::Value`, rejecting duplicate object keys at any
/// nesting depth.
pub fn parse_json_value_strict(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    struct StrictValue(Value);

    impl<'de> Deserialize<'de> for StrictValue {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct StrictVisitor;

            impl<'de> Visitor<'de> for StrictVisitor {
                type Value = Value;

                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("valid JSON without duplicate object keys")
                }

                fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                    Ok(Value::Bool(v))
                }

                fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                    Ok(Value::Number(v.into()))
                }

                fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                    Ok(Value::Number(v.into()))
                }

                fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                    serde_json::Number::from_f64(v)
                        .map(Value::Number)
                        .ok_or_else(|| serde::de::Error::custom("non-finite JSON number"))
                }

                fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                    Ok(Value::String(v.to_owned()))
                }

                fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                    Ok(Value::String(v))
                }

                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(Value::Null)
                }

                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(Value::Null)
                }

                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                    let mut out = Vec::new();
                    while let Some(StrictValue(elem)) = seq.next_element()? {
                        out.push(elem);
                    }
                    Ok(Value::Array(out))
                }

                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut out = serde_json::Map::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if out.contains_key(&key) {
                            return Err(serde::de::Error::custom(format!(
                                "duplicate field `{key}`"
                            )));
                        }
                        let StrictValue(val) = map.next_value()?;
                        out.insert(key, val);
                    }
                    Ok(Value::Object(out))
                }
            }

            deserializer.deserialize_any(StrictVisitor).map(StrictValue)
        }
    }

    serde_json::from_slice::<StrictValue>(bytes).map(|StrictValue(v)| v)
}

/// Validates that a JSON byte slice is syntactically valid and contains no duplicate object keys
/// at any nesting depth without materializing a `serde_json::Value` tree.
pub fn check_no_duplicate_json_keys(bytes: &[u8]) -> Result<(), serde_json::Error> {
    struct DuplicateKeyCheck;

    impl<'de> DeserializeSeed<'de> for DuplicateKeyCheck {
        type Value = ();

        fn deserialize<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(self)
        }
    }

    impl<'de> Visitor<'de> for DuplicateKeyCheck {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("valid JSON without duplicate object keys")
        }

        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }

        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            Ok(())
        }

        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            Ok(())
        }

        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            Ok(())
        }

        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            Ok(())
        }

        fn visit_string<E>(self, _: String) -> Result<(), E> {
            Ok(())
        }

        fn visit_none<E>(self) -> Result<(), E> {
            Ok(())
        }

        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            while seq.next_element_seed(DuplicateKeyCheck)?.is_some() {}
            Ok(())
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            let mut seen = HashSet::new();
            while let Some(key) = map.next_key::<String>()? {
                if !seen.insert(key.clone()) {
                    return Err(serde::de::Error::custom(format!("duplicate field `{key}`")));
                }
                map.next_value_seed(DuplicateKeyCheck)?;
            }
            Ok(())
        }
    }

    let mut de = serde_json::Deserializer::from_slice(bytes);
    DuplicateKeyCheck.deserialize(&mut de)?;
    de.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_strict_parsers_reject_duplicate_keys_in_objects_arrays_and_nested_maps() {
        let bad_cases = [
            r#"{"a":1,"a":2}"#,
            r#"{"outer":{"mode":"first_chapter","mode":"first_page"}}"#,
            r#"{"set_typography":{"volume_id":1,"patch":{"chapter_overrides":{"1":null,"1":{"tracking_em":0.05}}}}}"#,
            r#"[{"ok":1},{"dup":true,"dup":false}]"#,
        ];
        for raw in bad_cases {
            let v_err = parse_json_value_strict(raw.as_bytes()).unwrap_err();
            let c_err = check_no_duplicate_json_keys(raw.as_bytes()).unwrap_err();
            assert!(
                v_err.to_string().contains("duplicate field"),
                "{raw}: {v_err}"
            );
            assert!(
                c_err.to_string().contains("duplicate field"),
                "{raw}: {c_err}"
            );
        }

        let ok = r#"{"set_typography":{"volume_id":1,"patch":{"chapter_overrides":{"1":null,"2":{"tracking_em":0.05}}}}}"#;
        assert!(parse_json_value_strict(ok.as_bytes()).is_ok());
        assert!(check_no_duplicate_json_keys(ok.as_bytes()).is_ok());
    }
}
