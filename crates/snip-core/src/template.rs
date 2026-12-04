use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateVar {
    pub name: String,
    pub default: Option<String>,
}

/// Extracts unique `{{name}}` or `{{name:default}}` placeholders in order of first appearance.
pub fn extract_placeholders(payload: &str) -> Vec<TemplateVar> {
    let mut vars = Vec::new();
    let mut seen = Vec::new();
    let bytes = payload.as_bytes();
    let mut i = 0;

    while i + 3 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = payload[i + 2..].find("}}") {
                let inner = payload[i + 2..i + 2 + rel_end].trim();
                if !inner.is_empty() {
                    let (name, default) = match inner.split_once(':') {
                        Some((n, d)) => (n.trim().to_string(), Some(d.trim().to_string())),
                        None => (inner.to_string(), None),
                    };
                    if !name.is_empty() && !seen.contains(&name) {
                        seen.push(name.clone());
                        vars.push(TemplateVar { name, default });
                    }
                }
                i += 2 + rel_end + 2;
                continue;
            }
        }
        i += 1;
    }

    vars
}

/// Renders `{{name}}` and `{{name:default}}` using `values`, falling back to `default`.
pub fn render_template(payload: &str, values: &HashMap<String, String>) -> Result<String, String> {
    let mut out = String::with_capacity(payload.len());
    let bytes = payload.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if i + 3 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = payload[i + 2..].find("}}") {
                let inner = payload[i + 2..i + 2 + rel_end].trim();
                let (name, default) = match inner.split_once(':') {
                    Some((n, d)) => (n.trim(), Some(d.trim())),
                    None => (inner, None),
                };

                if let Some(val) = values.get(name).filter(|v| !v.is_empty()) {
                    out.push_str(val);
                } else if let Some(def) = default {
                    out.push_str(def);
                } else {
                    return Err(format!("Falta valor para la variable '{{{{{name}}}}}'"));
                }

                i += 2 + rel_end + 2;
                continue;
            }
        }
        let ch = payload[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_placeholders_in_order() {
        let tpl = "pg_dump -h {{host:127.0.0.1}} -U {{user}} {{db}} > {{db}}_bak.sql";
        let vars = extract_placeholders(tpl);
        assert_eq!(
            vars,
            vec![
                TemplateVar {
                    name: "host".into(),
                    default: Some("127.0.0.1".into())
                },
                TemplateVar {
                    name: "user".into(),
                    default: None
                },
                TemplateVar {
                    name: "db".into(),
                    default: None
                },
            ]
        );
    }

    #[test]
    fn renders_with_defaults_and_overrides() {
        let tpl = "psql -h {{host:127.0.0.1}} -U {{user:postgres}} {{db}}";
        let mut vals = HashMap::new();
        vals.insert("db".into(), "prod".into());
        vals.insert("host".into(), "10.8.0.2".into());
        let rendered = render_template(tpl, &vals).unwrap();
        assert_eq!(rendered, "psql -h 10.8.0.2 -U postgres prod");
    }

    #[test]
    fn errors_when_required_var_missing() {
        let tpl = "docker exec -it {{container}} sh";
        let vals = HashMap::new();
        assert!(render_template(tpl, &vals).is_err());
    }
}
