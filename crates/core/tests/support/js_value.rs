//! `serde_json::to_value` that keeps non-finite numbers distinguishable.
//!
//! serde_json writes NaN, +∞ and −∞ as `null`, the same as an absent
//! (`None`) value.  The TypeScript goldens carry the class: the dumper
//! (`tools/typescript-reference/overlay/scripts/rust-port/dump-goldens.ts`,
//! `encode`) writes them as the strings `"NaN"`, `"Infinity"`, `"-Infinity"`
//! and keeps `null` for `undefined`.  [`to_js_value`] encodes the Rust result
//! the same way, so the golden comparator can match the classes exactly.
//!
//! The serializer delegates everything to `serde_json::value::Serializer`
//! except `f32`/`f64`; compound values re-enter it through [`Enc`] so nested
//! numbers are encoded too.

use serde::ser::{self, Serialize, Serializer};
use serde_json::Value;

type Vs = serde_json::value::Serializer;
type Error = serde_json::Error;

pub fn to_js_value<T: Serialize + ?Sized>(v: &T) -> Result<Value, Error> {
    v.serialize(JsSer)
}

fn number(x: f64) -> Value {
    if x.is_nan() {
        Value::String("NaN".into())
    } else if x == f64::INFINITY {
        Value::String("Infinity".into())
    } else if x == f64::NEG_INFINITY {
        Value::String("-Infinity".into())
    } else {
        serde_json::to_value(x).expect("finite f64")
    }
}

/// A value to be serialized by [`JsSer`] whatever serializer is handed in.
struct Enc<'a, T: ?Sized>(&'a T);

impl<T: Serialize + ?Sized> Serialize for Enc<'_, T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        to_js_value(self.0)
            .map_err(ser::Error::custom)?
            .serialize(s)
    }
}

struct JsSer;

/// A serde_json compound whose elements are re-encoded through [`Enc`].
struct Compound<C>(C);

macro_rules! forward {
    ($($m:ident($($a:ident: $t:ty),*);)*) => {
        $(fn $m(self, $($a: $t),*) -> Result<Value, Error> { serde_json::value::Serializer.$m($($a),*) })*
    };
}

impl Serializer for JsSer {
    type Ok = Value;
    type Error = Error;
    type SerializeSeq = Compound<<Vs as Serializer>::SerializeSeq>;
    type SerializeTuple = Compound<<Vs as Serializer>::SerializeTuple>;
    type SerializeTupleStruct = Compound<<Vs as Serializer>::SerializeTupleStruct>;
    type SerializeTupleVariant = Compound<<Vs as Serializer>::SerializeTupleVariant>;
    type SerializeMap = Compound<<Vs as Serializer>::SerializeMap>;
    type SerializeStruct = Compound<<Vs as Serializer>::SerializeStruct>;
    type SerializeStructVariant = Compound<<Vs as Serializer>::SerializeStructVariant>;

    fn serialize_f32(self, v: f32) -> Result<Value, Error> {
        Ok(number(f64::from(v)))
    }
    fn serialize_f64(self, v: f64) -> Result<Value, Error> {
        Ok(number(v))
    }

    forward! {
        serialize_bool(v: bool);
        serialize_i8(v: i8);
        serialize_i16(v: i16);
        serialize_i32(v: i32);
        serialize_i64(v: i64);
        serialize_i128(v: i128);
        serialize_u8(v: u8);
        serialize_u16(v: u16);
        serialize_u32(v: u32);
        serialize_u64(v: u64);
        serialize_u128(v: u128);
        serialize_char(v: char);
        serialize_str(v: &str);
        serialize_bytes(v: &[u8]);
        serialize_none();
        serialize_unit();
        serialize_unit_struct(name: &'static str);
        serialize_unit_variant(name: &'static str, index: u32, variant: &'static str);
    }

    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Value, Error> {
        to_js_value(v)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        v: &T,
    ) -> Result<Value, Error> {
        to_js_value(v)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<Value, Error> {
        serde_json::value::Serializer.serialize_newtype_variant(name, index, variant, &Enc(v))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        serde_json::value::Serializer
            .serialize_seq(len)
            .map(Compound)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Error> {
        serde_json::value::Serializer
            .serialize_tuple(len)
            .map(Compound)
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Error> {
        serde_json::value::Serializer
            .serialize_tuple_struct(name, len)
            .map(Compound)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        serde_json::value::Serializer
            .serialize_tuple_variant(name, index, variant, len)
            .map(Compound)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        serde_json::value::Serializer
            .serialize_map(len)
            .map(Compound)
    }
    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Error> {
        serde_json::value::Serializer
            .serialize_struct(name, len)
            .map(Compound)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        serde_json::value::Serializer
            .serialize_struct_variant(name, index, variant, len)
            .map(Compound)
    }
}

macro_rules! compound {
    ($tr:ident, $m:ident) => {
        impl<C: ser::$tr<Ok = Value, Error = Error>> ser::$tr for Compound<C> {
            type Ok = Value;
            type Error = Error;
            fn $m<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                self.0.$m(&Enc(v))
            }
            fn end(self) -> Result<Value, Error> {
                self.0.end()
            }
        }
    };
    ($tr:ident, $m:ident, keyed) => {
        impl<C: ser::$tr<Ok = Value, Error = Error>> ser::$tr for Compound<C> {
            type Ok = Value;
            type Error = Error;
            fn $m<T: Serialize + ?Sized>(&mut self, key: &'static str, v: &T) -> Result<(), Error> {
                self.0.$m(key, &Enc(v))
            }
            fn end(self) -> Result<Value, Error> {
                self.0.end()
            }
        }
    };
}

compound!(SerializeSeq, serialize_element);
compound!(SerializeTuple, serialize_element);
compound!(SerializeTupleStruct, serialize_field);
compound!(SerializeTupleVariant, serialize_field);
compound!(SerializeStruct, serialize_field, keyed);
compound!(SerializeStructVariant, serialize_field, keyed);

impl<C: ser::SerializeMap<Ok = Value, Error = Error>> ser::SerializeMap for Compound<C> {
    type Ok = Value;
    type Error = Error;
    // Keys go to serde_json unchanged: its map-key serializer turns numbers
    // into strings itself and rejects anything else.
    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), Error> {
        self.0.serialize_key(k)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
        self.0.serialize_value(&Enc(v))
    }
    fn end(self) -> Result<Value, Error> {
        self.0.end()
    }
}
