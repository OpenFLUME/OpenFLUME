//! Parsing of the Setup → Extensibility JSON editors (port of
//! `src/ui/settingsJson.ts`): registers (object of finite numbers), logic rules
//! and controllers (arrays of objects).  Anything that parses here still goes
//! through the typed schema when applied.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvancedSection {
    Registers,
    Logic,
    Controllers,
}

impl AdvancedSection {
    pub fn label(self) -> &'static str {
        match self {
            AdvancedSection::Registers => "Registers",
            AdvancedSection::Logic => "Logic Rules",
            AdvancedSection::Controllers => "Controllers",
        }
    }
}

/// Parse and shape-check the editor text.
pub fn parse_advanced_config_json(section: AdvancedSection, text: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match section {
        AdvancedSection::Registers => {
            let Value::Object(map) = &value else {
                return Err("Registers must be a JSON object.".into());
            };
            if map
                .values()
                .any(|v| !v.as_f64().is_some_and(f64::is_finite))
            {
                return Err("Register values must be finite numbers.".into());
            }
        }
        AdvancedSection::Logic | AdvancedSection::Controllers => {
            let Value::Array(items) = &value else {
                let what = if section == AdvancedSection::Logic {
                    "Logic rules"
                } else {
                    "Controllers"
                };
                return Err(format!("{what} must be a JSON array."));
            };
            if items.iter().any(|v| !v.is_object()) {
                return Err("Each array entry must be a JSON object.".into());
            }
        }
    }
    Ok(value)
}
