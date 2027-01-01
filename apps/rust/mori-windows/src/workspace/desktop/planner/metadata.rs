use super::*;
use std::sync::Arc;

/// Keep the two v1 registers separate from body markup. Names entered in
/// the dialog may contain spaces, commas, '#' or '@' and never round-trip
/// through the quick-entry token grammar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub labels: Vec<String>,
    pub person: String,
}
pub fn tag_color(label: &str, dark: bool) -> u32 {
    let palette = if dark {
        [0x7db89b, 0x7aa8e8, 0xe58c6e, 0xdfb05c, 0xb192d6, 0x63baba]
    } else {
        [0x4f7a65, 0x3b73b9, 0xc96646, 0xb7812c, 0x7d5ba6, 0x2d8a8a]
    };
    let hash = label.encode_utf16().fold(2166136261u32, |hash, unit| {
        (hash ^ u32::from(unit)).wrapping_mul(16777619) & 0x7fff_ffff
    });
    palette[hash as usize % palette.len()]
}
impl Details {
    pub fn read(row: &Value) -> Option<Arc<Self>> {
        let fields = &row["details"];
        if fields.is_null() {
            return None;
        }
        let labels: Vec<_> = fields["labels"]["value"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let person = fields["relatedPerson"]["value"]
            .as_str()
            .unwrap_or_default();
        (!labels.is_empty() || !person.is_empty()).then(|| {
            Arc::new(Self {
                labels,
                person: person.into(),
            })
        })
    }
    pub fn valid_label(name: &str) -> bool {
        valid(name, 24) && name.trim() == name && !name.chars().any(char::is_control)
    }
    pub fn valid_person(name: &str) -> bool {
        name.encode_utf16().count() <= 80 && !name.chars().any(char::is_control)
    }
    pub fn summary(&self) -> String {
        self.labels
            .iter()
            .map(|label| format!("#{label}"))
            .chain((!self.person.is_empty()).then(|| format!("@{}", self.person)))
            .collect::<Vec<_>>()
            .join("  ")
    }
}
#[derive(Clone, Debug)]
pub struct DetailsChange {
    pub id: String,
    pub routine: bool,
    pub prior: Details,
    pub value: Details,
}
impl DetailsChange {
    pub(super) fn write(self, state: &mut Value, stamp: u64) -> Result<()> {
        let Self {
            id,
            routine,
            prior,
            value,
        } = self;
        let labels = prior.labels != value.labels;
        let person = prior.person != value.person;
        if !labels && !person {
            return Ok(());
        }
        let row = state["rows"]
            .as_array_mut()
            .ok_or(INVALID)?
            .iter_mut()
            .find(|r| {
                r["id"] == id
                    && r["deleted"] == false
                    && r["kind"] == if routine { "routine" } else { "item" }
            })
            .ok_or(STALE)?;
        let current = Details::read(row).unwrap_or_default();
        if labels && prior.labels != current.labels || person && prior.person != current.person {
            return Err(STALE);
        }
        if labels {
            let mut seen = HashSet::new();
            if value.labels.len() > 6
                || value
                    .labels
                    .iter()
                    .any(|name| !Details::valid_label(name) || !seen.insert(name))
            {
                return Err("每项最多 6 个标签，每个最多 24 个字符。");
            }
        }
        if person && !Details::valid_person(&value.person) {
            return Err("请输入 80 个字符以内的姓名。");
        }
        let register = |v: Value| json!({"actor":1,"clock":stamp,"value":v});
        if person {
            row["details"]["relatedPerson"] = register(json!(value.person));
        }
        if labels {
            row["details"]["labels"] = register(json!(value.labels));
            let catalog = state["labelCatalog"].as_array_mut().ok_or(INVALID)?;
            for name in value.labels {
                if !catalog.iter().any(|v| v == &name) {
                    catalog.push(json!(name))
                }
            }
        }
        Ok(())
    }
}
