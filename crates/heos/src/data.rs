//! Decoder for the embedded fluid blob (`data/fluids.bin`, written by
//! `scripts/rust-port/heos-pack-fluids.mjs`).  The blob is a tiny binary JSON
//! whose numbers are the exact doubles CoolProp holds in memory after its
//! own (rapidjson, normal-precision) parse of the fluid files; see the
//! packer's header for why that matters.

use crate::error::{HeosError, Result};
use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!("../data/fluids.bin");

/// Decoded JSON-like value.
#[derive(Debug, Clone)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    NumArr(Vec<f64>),
    Obj(Vec<(u16, Value)>),
}

struct Index {
    keys: Vec<String>,
    fluids: Vec<(String, usize, usize)>,
    base: usize,
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut r = Reader { b: BLOB, pos: 0 };
        assert_eq!(&BLOB[0..8], b"OFHEOS01", "fluid blob magic");
        r.pos = 8;
        let nk = r.u32() as usize;
        let keys = (0..nk).map(|_| r.string()).collect();
        let nf = r.u32() as usize;
        let mut fluids = Vec::with_capacity(nf);
        for _ in 0..nf {
            let name = r.string();
            let off = r.u32() as usize;
            let len = r.u32() as usize;
            fluids.push((name, off, len));
        }
        Index { keys, fluids, base: r.pos }
    })
}

/// Names of the packed fluids in catalogue (code-point sorted) order.
pub(crate) fn fluid_names() -> impl Iterator<Item = &'static str> {
    index().fluids.iter().map(|f| f.0.as_str())
}

pub(crate) fn fluid_count() -> usize {
    index().fluids.len()
}

/// Decode the JSON document of fluid `i`.
pub(crate) fn fluid_doc(i: usize) -> Doc {
    let ix = index();
    let (_, off, len) = &ix.fluids[i];
    let start = ix.base + off;
    let mut r = Reader { b: &BLOB[start..start + len], pos: 0 };
    Doc { v: r.value() }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> u8 {
        let v = self.b[self.pos];
        self.pos += 1;
        v
    }
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.b[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        v
    }
    fn f64(&mut self) -> f64 {
        let v = f64::from_le_bytes(self.b[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        v
    }
    fn varint(&mut self) -> usize {
        let mut v = 0usize;
        let mut shift = 0;
        loop {
            let byte = self.u8();
            v |= ((byte & 0x7f) as usize) << shift;
            if byte & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
    }
    fn string(&mut self) -> String {
        let n = self.varint();
        let s = std::str::from_utf8(&self.b[self.pos..self.pos + n])
            .expect("utf8 in fluid blob")
            .to_owned();
        self.pos += n;
        s
    }
    fn value(&mut self) -> Value {
        match self.u8() {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => Value::Num(self.f64()),
            4 => Value::Str(self.string()),
            5 => {
                let n = self.varint();
                Value::Arr((0..n).map(|_| self.value()).collect())
            }
            6 => {
                let n = self.varint();
                Value::Obj(
                    (0..n)
                        .map(|_| {
                            let k = self.varint() as u16;
                            (k, self.value())
                        })
                        .collect(),
                )
            }
            7 => {
                let n = self.varint();
                Value::NumArr((0..n).map(|_| self.f64()).collect())
            }
            t => panic!("bad tag {t} in fluid blob"),
        }
    }
}

/// A borrowed view on a decoded value with `cpjson`-style accessors.
#[derive(Debug, Clone)]
pub(crate) struct Doc {
    pub v: Value,
}

#[derive(Clone, Copy)]
pub(crate) struct Node<'a>(pub &'a Value);

impl Doc {
    pub fn root(&self) -> Node<'_> {
        Node(&self.v)
    }
}

fn missing(key: &str) -> HeosError {
    HeosError::Data(format!("missing or invalid key [{key}]"))
}

impl<'a> Node<'a> {
    pub fn get(self, key: &str) -> Option<Node<'a>> {
        let keys = &index().keys;
        match self.0 {
            Value::Obj(entries) => entries
                .iter()
                .find(|(k, _)| keys[*k as usize] == key)
                .map(|(_, v)| Node(v)),
            _ => None,
        }
    }
    pub fn has(self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn at(self, key: &str) -> Result<Node<'a>> {
        self.get(key).ok_or_else(|| missing(key))
    }
    pub fn as_f64(self) -> Option<f64> {
        match self.0 {
            Value::Num(x) => Some(*x),
            _ => None,
        }
    }
    pub fn f64(self, key: &str) -> Result<f64> {
        self.at(key)?.as_f64().ok_or_else(|| missing(key))
    }
    pub fn f64_or(self, key: &str, default: f64) -> f64 {
        self.get(key).and_then(|n| n.as_f64()).unwrap_or(default)
    }
    pub fn as_vec(self) -> Option<Vec<f64>> {
        match self.0 {
            Value::NumArr(v) => Some(v.clone()),
            Value::Arr(v) if v.is_empty() => Some(Vec::new()),
            Value::Num(x) => Some(vec![*x]),
            _ => None,
        }
    }
    pub fn vec(self, key: &str) -> Result<Vec<f64>> {
        self.at(key)?.as_vec().ok_or_else(|| missing(key))
    }
    pub fn str(self, key: &str) -> Result<&'a str> {
        match self.at(key)?.0 {
            Value::Str(s) => Ok(s.as_str()),
            _ => Err(missing(key)),
        }
    }
    pub fn bool(self, key: &str) -> Result<bool> {
        match self.at(key)?.0 {
            Value::Bool(b) => Ok(*b),
            _ => Err(missing(key)),
        }
    }
    pub fn strings(self, key: &str) -> Result<Vec<String>> {
        match self.at(key)?.0 {
            Value::Arr(v) => v
                .iter()
                .map(|x| match x {
                    Value::Str(s) => Ok(s.clone()),
                    _ => Err(missing(key)),
                })
                .collect(),
            _ => Err(missing(key)),
        }
    }
    pub fn items(self) -> Vec<Node<'a>> {
        match self.0 {
            Value::Arr(v) => v.iter().map(Node).collect(),
            _ => Vec::new(),
        }
    }
    pub fn is_array(self) -> bool {
        matches!(self.0, Value::Arr(_) | Value::NumArr(_))
    }
    pub fn is_empty_object(self) -> bool {
        matches!(self.0, Value::Obj(v) if v.is_empty())
    }
}
