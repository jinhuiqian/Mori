//! StandardMessageCodec subset used by launcherRequest. The platform thread
//! owns all messages. Never put text, file paths or object pointers into HWND
//! messages. Lengths, nesting and UTF-8 are checked before constructing rows.
use serde_json::{Map, Value};

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let part = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(part)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn size(&mut self) -> Option<usize> {
        let n = match self.byte()? {
            254 => u16::from_le_bytes(self.take(2)?.try_into().ok()?) as usize,
            255 => u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize,
            n => n as usize,
        };
        (n <= self.bytes.len().saturating_sub(self.at)).then_some(n)
    }
    fn value(&mut self, level: u8) -> Option<Value> {
        if level > 34 {
            return None;
        }
        Some(match self.byte()? {
            0 => Value::Null,
            1 => Value::Bool(true),
            2 => Value::Bool(false),
            3 => Value::from(i32::from_le_bytes(self.take(4)?.try_into().ok()?)),
            4 => Value::from(i64::from_le_bytes(self.take(8)?.try_into().ok()?)),
            6 => {
                self.take((8 - self.at % 8) % 8)?;
                Value::from(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
            }
            5 | 7 => {
                let n = self.size()?;
                Value::String(std::str::from_utf8(self.take(n)?).ok()?.into())
            }
            8 => {
                use base64::Engine;
                let n = self.size()?;
                Value::String(base64::engine::general_purpose::STANDARD.encode(self.take(n)?))
            }
            12 => {
                let n = self.size()?;
                if n > 100000 {
                    return None;
                }
                let mut list = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    list.push(self.value(level + 1)?)
                }
                Value::Array(list)
            }
            13 => {
                let n = self.size()?;
                if n > 100000 {
                    return None;
                }
                let mut fields = Map::new();
                for _ in 0..n {
                    let Value::String(name) = self.value(level + 1)? else {
                        return None;
                    };
                    let field = self.value(level + 1)?;
                    fields.insert(name, field);
                }
                Value::Object(fields)
            }
            _ => return None,
        })
    }
}
pub fn decode(raw: &[u8]) -> Option<Value> {
    if raw.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut cursor = Cursor { bytes: raw, at: 0 };
    let value = cursor.value(0)?;
    (cursor.at == raw.len()).then_some(value)
}
fn size(n: usize, b: &mut Vec<u8>) {
    if n < 254 {
        b.push(n as u8)
    } else if n <= 65535 {
        b.push(254);
        b.extend((n as u16).to_le_bytes());
    } else {
        b.push(255);
        b.extend((n as u32).to_le_bytes());
    }
}
fn string(s: &str, b: &mut Vec<u8>) {
    b.push(7);
    size(s.len(), b);
    b.extend(s.as_bytes());
}
fn push(v: &Value, b: &mut Vec<u8>) {
    match v {
        Value::Null => b.push(0),
        Value::Bool(true) => b.push(1),
        Value::Bool(false) => b.push(2),
        Value::Number(n) => {
            if let Some(num) = n.as_i64() {
                if let Ok(small) = i32::try_from(num) {
                    b.push(3);
                    b.extend(small.to_le_bytes())
                } else {
                    b.push(4);
                    b.extend(num.to_le_bytes())
                }
            } else {
                b.push(6);
                b.resize(b.len().next_multiple_of(8), 0);
                b.extend(n.as_f64().unwrap_or_default().to_le_bytes());
            }
        }
        Value::String(s) => string(s, b),
        Value::Array(a) => {
            b.push(12);
            size(a.len(), b);
            for item in a {
                push(item, b)
            }
        }
        Value::Object(o) => {
            b.push(13);
            size(o.len(), b);
            for (k, v) in o {
                string(k, b);
                push(v, b)
            }
        }
    }
}
pub fn encode(value: &Value) -> Vec<u8> {
    let mut buf = Vec::new();
    push(value, &mut buf);
    buf
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_values_and_rejected_messages() {
        let v = serde_json::json!({"method":"launcher.workspace","arguments":{"revision":97563309810i64,"v":[null,true,false,1.25,-99,"中文".repeat(80)]}});
        let bytes = encode(&v);
        assert_eq!(decode(&bytes), Some(v));
        for n in 0..bytes.len() {
            assert!(decode(&bytes[..n]).is_none());
        }
        assert!(decode(&[13, 255, 255, 255, 255, 255]).is_none());
        assert!(decode(&[7, 1, 254]).is_none());
    }
}
