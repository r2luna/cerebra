//! The one serializer Cerebra uses to look inside payloads (ADR 0002 D4, D5).
//!
//! It builds a `serde_json::Value` under a policy that decides what a sensitive value becomes.
//! A sensitive wrapper serializes as the newtype struct [`HIDDEN`]; only this walker reacts to
//! that name, by handing the wrapper a one-shot [`Token`] right before calling it. Any other
//! serializer, including a `serde_json` call made from inside a user's serde hook while the
//! walker runs, finds no token and gets `[redacted]`. Each walk owns its secret frame, so a
//! walk started inside another one (a nested `cerebra::redact`) can't disturb it.
//!
//! Methods generic over a value only call it and hand the result to a non-generic helper,
//! which is where every policy decision lives (coverage counts the best single instantiation
//! of a generic function; AGENTS.md).

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use serde::Serialize;
use serde::ser::{self, Serializer as _};
use serde_json::{Map, Value};

use super::secrets::Secrets;
use super::{HIDDEN, REDACTED, STORED, Token, envelope, handing};

/// What a sensitive value becomes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Policy {
    /// Snapshots: `"[redacted]"`.
    Redact,
    /// Message redaction: `"[redacted]"`, and every scalar inside is recorded as a secret.
    Collect,
    /// Inside a sensitive value while collecting: every scalar is a secret.
    Secret,
    /// Queue and durable storage: an encrypted, versioned envelope per sensitive value.
    Store,
}

#[derive(Clone)]
pub(crate) struct Walker {
    policy: Policy,
    frame: Rc<RefCell<Secrets>>,
}

/// An error while walking. Its text never contains a value: only serde's own messages and
/// Cerebra's fixed ones.
#[derive(Debug)]
pub(crate) struct WalkError(pub(crate) String);

impl fmt::Display for WalkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WalkError {}

impl ser::Error for WalkError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

type Walked = Result<Value, WalkError>;

impl Walker {
    fn new(policy: Policy) -> Self {
        Self {
            policy,
            frame: Rc::new(RefCell::new(Secrets::default())),
        }
    }

    fn with(&self, policy: Policy) -> Self {
        Self {
            policy,
            frame: Rc::clone(&self.frame),
        }
    }

    /// Every secret reachable from `value`.
    pub(crate) fn collect<T: Serialize + ?Sized>(value: &T) -> Secrets {
        let walker = Self::new(Policy::Collect);
        let result = value.serialize(walker.clone());
        walker.finish(&result)
    }

    /// `value` as JSON with every sensitive value redacted.
    pub(crate) fn snapshot<T: Serialize + ?Sized>(value: &T) -> Value {
        value.serialize(Self::new(Policy::Redact)).unwrap_or(Value::Null)
    }

    /// `value` as stored: every sensitive value an encrypted envelope.
    pub(crate) fn store<T: Serialize + ?Sized>(value: &T) -> Walked {
        value.serialize(Self::new(Policy::Store))
    }

    fn finish(&self, result: &Walked) -> Secrets {
        let mut frame = self.frame.borrow_mut();
        if result.is_err() {
            // The payload's own serialization failed: some secrets may never have been reached.
            frame.mark_incomplete();
        }
        std::mem::take(&mut frame)
    }

    /// A child's result: storage must be complete, so errors propagate; elsewhere the failing
    /// child becomes `null` and its siblings are still visited, and a failure inside a secret
    /// makes the collection incomplete (messages are then withheld).
    fn absorb(&self, result: Walked) -> Walked {
        match (result, self.policy) {
            (Ok(value), _) => Ok(value),
            (Err(error), Policy::Store) => Err(error),
            (Err(_), Policy::Secret) => {
                self.frame.borrow_mut().mark_incomplete();
                Ok(Value::Null)
            }
            (Err(_), Policy::Redact | Policy::Collect) => Ok(Value::Null),
        }
    }

    /// A scalar, encoded exactly as `serde_json` does; inside a secret it is recorded, also in
    /// the other forms a message may print it in (`renderings`): a float `48291.0` displays as
    /// `48291`, an `f32` widened to `f64` shows more digits, an integer may be printed in hex.
    fn leaf(&self, value: Result<Value, serde_json::Error>, display: Vec<String>) -> Walked {
        // Infallible with the `arbitrary_precision` JSON numbers Laravel enables; kept as an error.
        let value = value.map_err(ser::Error::custom)?;
        if self.policy == Policy::Secret {
            let mut frame = self.frame.borrow_mut();
            match &value {
                Value::String(text) => frame.record(text.clone()),
                Value::Number(number) => frame.record(number.to_string()),
                _ => {}
            }
            for shown in display {
                frame.record(shown);
            }
        }
        Ok(value)
    }

    /// The token and walker for the newtype struct `name`.
    fn enter(&self, name: &str) -> (Option<Token>, Self) {
        match (name, self.policy) {
            (HIDDEN, Policy::Collect | Policy::Secret) => (Some(Token::Reveal), self.with(Policy::Secret)),
            (HIDDEN, Policy::Store) => (Some(Token::Reveal), self.clone()),
            (STORED, _) => (Some(Token::Transparent), self.clone()),
            _ => (None, self.clone()),
        }
    }

    /// What the newtype struct `name` becomes, given what its contents walked to.
    fn exit(&self, name: &str, result: Walked) -> Walked {
        match (name, self.policy) {
            (HIDDEN, Policy::Collect) => {
                self.with(Policy::Secret).absorb(result)?;
                Ok(Value::from(REDACTED))
            }
            (HIDDEN, Policy::Store) => envelope(&result?),
            _ => self.absorb(result),
        }
    }

    /// A map key: a string, or a number or boolean written as one. Storage refuses others,
    /// as `serde_json` does; diagnostics write them as JSON text.
    fn key(&self, value: Walked) -> Result<String, WalkError> {
        match (self.absorb(value)?, self.policy) {
            (Value::String(text), _) => Ok(text),
            (value @ (Value::Number(_) | Value::Bool(_)), _) => Ok(value.to_string()),
            (_, Policy::Store) => Err(WalkError("a map key must be a string".to_owned())),
            (value, _) => Ok(value.to_string()),
        }
    }

    fn bytes(&self, bytes: &[u8]) -> Walked {
        if self.policy == Policy::Secret {
            self.frame
                .borrow_mut()
                .record(String::from_utf8_lossy(bytes).into_owned());
        }
        self.leaf(serde_json::value::Serializer.serialize_bytes(bytes), Vec::new())
    }
}

/// Wrap `value` in `{"variant": value}`, as `serde_json` writes enum variants with data.
fn tagged(variant: Option<&'static str>, value: Value) -> Value {
    match variant {
        Some(variant) => Value::Object(Map::from_iter([(variant.to_owned(), value)])),
        None => value,
    }
}

macro_rules! leaves {
    ($($method:ident($ty:ty, $display:ident);)*) => {$(
        fn $method(self, value: $ty) -> Walked {
            let display = leaves!(@display $display, value);
            self.leaf(serde_json::value::Serializer.$method(value), display)
        }
    )*};
    (@display float, $value:ident) => { floats(f64::from($value), $value.to_string(), format!("{:e}", $value)) };
    (@display integer, $value:ident) => {
        integers(format!("{:x}", $value), format!("{:X}", $value), $value.to_string().len())
    };
    (@display same, $value:ident) => { Vec::new() };
}

/// The other ways a message shows a float: as it displays, widened to `f64` (an `f32` shows
/// more digits then), and in exponent form (audit M2).
fn floats(wide: f64, shown: String, exponent: String) -> Vec<String> {
    vec![shown, wide.to_string(), exponent, format!("{wide:e}")]
}

/// The other ways a message shows an integer: in hex with its prefix, and bare hex when it is
/// as long as the decimal form, so a small number's hex (`10` is `a`) doesn't redact every
/// letter (audit M2).
fn integers(lower: String, upper: String, decimal: usize) -> Vec<String> {
    let mut forms = vec![format!("0x{lower}"), format!("0X{upper}")];
    if lower.len() >= decimal.max(4) {
        forms.extend([lower, upper]);
    }
    forms
}

impl ser::Serializer for Walker {
    type Ok = Value;
    type Error = WalkError;
    type SerializeSeq = Seq;
    type SerializeTuple = Seq;
    type SerializeTupleStruct = Seq;
    type SerializeTupleVariant = Seq;
    type SerializeMap = Object;
    type SerializeStruct = Object;
    type SerializeStructVariant = Object;

    leaves! {
        serialize_bool(bool, same);
        serialize_i8(i8, integer);
        serialize_i16(i16, integer);
        serialize_i32(i32, integer);
        serialize_i64(i64, integer);
        serialize_i128(i128, integer);
        serialize_u8(u8, integer);
        serialize_u16(u16, integer);
        serialize_u32(u32, integer);
        serialize_u64(u64, integer);
        serialize_u128(u128, integer);
        serialize_f32(f32, float);
        serialize_f64(f64, float);
        serialize_char(char, same);
        serialize_str(&str, same);
    }

    fn serialize_bytes(self, value: &[u8]) -> Walked {
        self.bytes(value)
    }

    fn serialize_none(self) -> Walked {
        Ok(Value::Null)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Walked {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Walked {
        Ok(Value::Null)
    }

    fn serialize_unit_struct(self, _: &'static str) -> Walked {
        Ok(Value::Null)
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Walked {
        Ok(Value::from(variant))
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, name: &'static str, value: &T) -> Walked {
        let (token, child) = self.enter(name);
        let result = handing(token, || value.serialize(child));
        self.exit(name, result)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Walked {
        let result = value.serialize(self.clone());
        Ok(tagged(Some(variant), self.absorb(result)?))
    }

    fn serialize_seq(self, length: Option<usize>) -> Result<Seq, WalkError> {
        Ok(Seq::new(self, None, length))
    }

    fn serialize_tuple(self, length: usize) -> Result<Seq, WalkError> {
        Ok(Seq::new(self, None, Some(length)))
    }

    fn serialize_tuple_struct(self, _: &'static str, length: usize) -> Result<Seq, WalkError> {
        Ok(Seq::new(self, None, Some(length)))
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        length: usize,
    ) -> Result<Seq, WalkError> {
        Ok(Seq::new(self, Some(variant), Some(length)))
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Object, WalkError> {
        Ok(Object::new(self, None))
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Object, WalkError> {
        Ok(Object::new(self, None))
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Object, WalkError> {
        Ok(Object::new(self, Some(variant)))
    }
}

/// A list, tuple, or tuple variant being walked.
pub(crate) struct Seq {
    walker: Walker,
    variant: Option<&'static str>,
    items: Vec<Value>,
}

impl Seq {
    fn new(walker: Walker, variant: Option<&'static str>, length: Option<usize>) -> Self {
        Self {
            walker,
            variant,
            items: Vec::with_capacity(length.unwrap_or_default()),
        }
    }

    fn push(&mut self, result: Walked) -> Result<(), WalkError> {
        self.items.push(self.walker.absorb(result)?);
        Ok(())
    }

    fn finish(self) -> Value {
        tagged(self.variant, Value::Array(self.items))
    }
}

macro_rules! seq_impls {
    ($($trait:ident :: $method:ident),*) => {$(
        impl ser::$trait for Seq {
            type Ok = Value;
            type Error = WalkError;

            fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), WalkError> {
                let result = value.serialize(self.walker.clone());
                self.push(result)
            }

            fn end(self) -> Walked {
                Ok(self.finish())
            }
        }
    )*};
}

seq_impls!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

/// A map, struct, or struct variant being walked.
pub(crate) struct Object {
    walker: Walker,
    variant: Option<&'static str>,
    entries: Map<String, Value>,
    key: String,
}

impl Object {
    fn new(walker: Walker, variant: Option<&'static str>) -> Self {
        Self {
            walker,
            variant,
            entries: Map::new(),
            key: String::new(),
        }
    }

    fn insert(&mut self, key: String, result: Walked) -> Result<(), WalkError> {
        let value = self.walker.absorb(result)?;
        self.entries.insert(key, value);
        Ok(())
    }

    fn finish(self) -> Value {
        tagged(self.variant, Value::Object(self.entries))
    }
}

impl ser::SerializeMap for Object {
    type Ok = Value;
    type Error = WalkError;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), WalkError> {
        let result = key.serialize(self.walker.clone());
        self.key = self.walker.key(result)?;
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), WalkError> {
        let result = value.serialize(self.walker.clone());
        let key = std::mem::take(&mut self.key);
        self.insert(key, result)
    }

    fn end(self) -> Walked {
        Ok(self.finish())
    }
}

macro_rules! object_impls {
    ($($trait:ident),*) => {$(
        impl ser::$trait for Object {
            type Ok = Value;
            type Error = WalkError;

            fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> Result<(), WalkError> {
                let result = value.serialize(self.walker.clone());
                self.insert(key.to_owned(), result)
            }

            fn end(self) -> Walked {
                Ok(self.finish())
            }
        }
    )*};
}

object_impls!(SerializeStruct, SerializeStructVariant);
