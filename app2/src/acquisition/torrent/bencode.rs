use std::collections::BTreeMap;

pub(super) struct Node<'a> {
    pub encoded: &'a [u8],
    value: Value<'a>,
}

enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Node<'a>>),
    Dict(BTreeMap<&'a [u8], Node<'a>>),
}

impl<'a> Node<'a> {
    pub fn bytes(&self) -> Result<&'a [u8], String> {
        match self.value {
            Value::Bytes(bytes) => Ok(bytes),
            _ => Err("expected byte string".into()),
        }
    }

    pub fn integer(&self) -> Result<u64, String> {
        match self.value {
            Value::Int(value) if value >= 0 => Ok(value as u64),
            _ => Err("expected nonnegative integer".into()),
        }
    }

    pub fn list(&self) -> Result<&[Self], String> {
        match &self.value {
            Value::List(items) => Ok(items),
            _ => Err("expected bencoded list".into()),
        }
    }

    pub fn get(&self, key: &[u8]) -> Option<&Self> {
        match &self.value {
            Value::Dict(items) => items.get(key),
            _ => None,
        }
    }

    pub fn required(&self, key: &[u8]) -> Result<&Self, String> {
        self.get(key).ok_or_else(|| "missing metainfo field".into())
    }
}

struct Decoder<'a> {
    input: &'a [u8],
    cursor: usize,
    nodes: usize,
}

impl<'a> Decoder<'a> {
    fn number(&mut self, stop: u8) -> Result<i64, String> {
        let start = self.cursor;
        let remaining = &self.input[start..];
        let len = remaining
            .iter()
            .take(21)
            .position(|v| *v == stop)
            .ok_or("invalid bencoded number")?;
        let number = std::str::from_utf8(&remaining[..len]).map_err(|_| "invalid number")?;
        let digits = number.strip_prefix('-').unwrap_or(number);
        if digits.is_empty()
            || !digits.bytes().all(|v| v.is_ascii_digit())
            || (digits.starts_with('0') && number != "0")
        {
            return Err("noncanonical number".into());
        }
        let value = number.parse().map_err(|_| "number outside bounds")?;
        self.cursor += len + 1;
        Ok(value)
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let length = usize::try_from(self.number(b':')?).map_err(|_| "invalid length")?;
        let end = self.cursor.checked_add(length).ok_or("length overflow")?;
        let bytes = self
            .input
            .get(self.cursor..end)
            .ok_or("truncated metainfo")?;
        self.cursor = end;
        Ok(bytes)
    }

    fn node(&mut self, depth: usize) -> Result<Node<'a>, String> {
        self.nodes += 1;
        if depth > 16 || self.nodes > 16_384 {
            return Err("metainfo complexity exceeds policy".into());
        }
        let start = self.cursor;
        let value = match self.input.get(start).copied() {
            Some(b'i') => {
                self.cursor += 1;
                Value::Int(self.number(b'e')?)
            }
            Some(b'0'..=b'9') => Value::Bytes(self.bytes()?),
            Some(b'l') => {
                self.cursor += 1;
                let mut entries = Vec::new();
                while self.input.get(self.cursor) != Some(&b'e') {
                    entries.push(self.node(depth + 1)?);
                }
                self.cursor += 1;
                Value::List(entries)
            }
            Some(b'd') => {
                self.cursor += 1;
                let mut entries = BTreeMap::new();
                let mut previous = None;
                while self.input.get(self.cursor) != Some(&b'e') {
                    let key = self.bytes()?;
                    if previous.is_some_and(|last| last >= key) {
                        return Err("duplicate or unordered metainfo key".into());
                    }
                    previous = Some(key);
                    entries.insert(key, self.node(depth + 1)?);
                }
                self.cursor += 1;
                Value::Dict(entries)
            }
            _ => return Err("invalid bencoded value".into()),
        };
        Ok(Node {
            encoded: &self.input[start..self.cursor],
            value,
        })
    }
}

pub(super) fn decode(input: &[u8]) -> Result<Node<'_>, String> {
    let mut decoder = Decoder {
        input,
        cursor: 0,
        nodes: 0,
    };
    let root = decoder.node(0)?;
    if decoder.cursor != input.len() {
        return Err("trailing metainfo bytes".into());
    }
    Ok(root)
}
