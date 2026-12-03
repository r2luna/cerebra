//! `cerebra:run`'s input: a typed answer, and the JSON payload it builds, decoded into a payload
//! with nested, optional, enum and sensitive fields. Never a panic, never an error that quotes
//! the input.

#![no_main]

use arbitrary::Arbitrary;
use cerebra::{Sensitive, SensitiveString};
use libfuzzer_sys::fuzz_target;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub enum Plan {
    Free,
    Paid { seats: u32 },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Address {
    pub city: String,
    pub zip: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub email: String,
    pub quantity: i64,
    pub price: f64,
    pub gift: bool,
    pub card: SensitiveString,
    pub pin: Option<Sensitive<u16>>,
    pub plan: Plan,
    pub address: Option<Address>,
    pub tags: Vec<String>,
}

#[derive(Debug, Arbitrary)]
struct Input<'a> {
    kind: u8,
    answer: &'a str,
    json: &'a [u8],
}

fuzz_target!(|input: Input<'_>| {
    cerebra::__fuzz::answer::<Order>(input.kind, input.answer, input.json);
});
