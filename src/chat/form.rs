use super::*;

#[derive(Default)]
pub struct McpForm {
    pub fields: HashMap<String, String>,
    pub raw: String,
}

impl McpForm {
    pub fn supported(params: &Value) -> bool {
        matches!(
            params["mode"].as_str(),
            Some("form" | "openai/form" | "openaiForm")
        ) && params["requestedSchema"].is_object()
    }

    pub fn structured(schema: &Value) -> bool {
        schema["properties"].as_object().is_some_and(|properties| {
            properties
                .values()
                .all(|field| match field["type"].as_str() {
                    Some("string") => {
                        field["enum"]
                            .as_array()
                            .is_none_or(|items| items.iter().all(Value::is_string))
                            && field["oneOf"].as_array().is_none_or(|items| {
                                items.iter().all(|item| item["const"].is_string())
                            })
                    }
                    Some("number" | "integer" | "boolean") => field["enum"].is_null(),
                    _ => false,
                })
        })
    }

    pub fn required(schema: &Value, name: &str) -> bool {
        schema["required"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|key| key == name))
    }

    pub fn parse(field: &Value, input: &str) -> Option<Value> {
        match field["type"].as_str()? {
            "string" => {
                let length = input.chars().count() as u64;
                if length < field["minLength"].as_u64().unwrap_or_default()
                    || length > field["maxLength"].as_u64().unwrap_or(u64::MAX)
                    || field["enum"]
                        .as_array()
                        .is_some_and(|items| !items.iter().any(|item| item == input))
                    || field["oneOf"]
                        .as_array()
                        .is_some_and(|items| !items.iter().any(|item| item["const"] == input))
                {
                    return None;
                }
                Some(json!(input))
            }
            "boolean" => input.parse::<bool>().ok().map(Value::Bool),
            "integer" | "number" => {
                let number = input.trim().parse::<serde_json::Number>().ok()?;
                let value = number.as_f64()?;
                if field["type"] == "integer" && !number.is_i64() && !number.is_u64()
                    || field["minimum"].as_f64().is_some_and(|min| value < min)
                    || field["maximum"].as_f64().is_some_and(|max| value > max)
                {
                    return None;
                }
                Some(Value::Number(number))
            }
            _ => None,
        }
    }

    pub fn content(&self, params: &Value) -> Option<Value> {
        if !Self::supported(params) {
            return None;
        }
        let schema = &params["requestedSchema"];
        let values = if Self::structured(schema) {
            let mut values = serde_json::Map::new();
            for (name, field) in schema["properties"].as_object()? {
                if let Some(input) = self.fields.get(name) {
                    values.insert(name.to_owned(), Self::parse(field, input)?);
                }
            }
            values
        } else {
            serde_json::from_str::<serde_json::Map<String, Value>>(&self.raw).ok()?
        };
        schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|key| key.as_str().is_some_and(|key| values.contains_key(key)))
            .then_some(Value::Object(values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_form_preserves_false_and_validates_values() {
        let mut form = McpForm::default();
        let mut params = json!({"mode":"form","requestedSchema":{"required":["count","confirm"],"properties":{
            "count":{"type":"integer","minimum":1,"maximum":3},"confirm":{"type":"boolean"},
            "route":{"type":"string","oneOf":[{"title":"Local","const":"local"}]},
            "label":{"type":"string","minLength":2,"maxLength":3}
        }}});
        assert_eq!(form.content(&params), None);
        form.fields.insert("confirm".into(), "false".into());
        for invalid in ["0", "1.5", "4", "NaN"] {
            form.fields.insert("count".into(), invalid.into());
            assert_eq!(form.content(&params), None);
        }
        form.fields.insert("count".into(), "2".into());
        form.fields.insert("route".into(), "remote".into());
        assert_eq!(form.content(&params), None);
        form.fields.insert("route".into(), "local".into());
        form.fields.insert("label".into(), "测试".into());
        for mode in ["form", "openai/form", "openaiForm"] {
            params["mode"] = json!(mode);
            assert_eq!(
                form.content(&params),
                Some(json!({"confirm":false,"count":2,"route":"local","label":"测试"}))
            );
        }
        params["mode"] = json!("openai/userVerification");
        assert!(form.content(&params).is_none());
    }

    #[test]
    fn complex_forms_require_an_object_and_required_keys() {
        let params = json!({"mode":"openai/form","requestedSchema":{"required":["data"],"properties":{"data":{"type":"array"}}}});
        let mut form = McpForm::default();
        for invalid in ["{}", "[]", "not-json"] {
            form.raw = invalid.into();
            assert!(form.content(&params).is_none());
        }
        form.raw = r#"{"data":[1,2]}"#.into();
        assert_eq!(form.content(&params), Some(json!({"data":[1,2]})));
    }
}
