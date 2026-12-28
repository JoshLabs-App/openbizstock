//! Strong types for accounting correctness: money is integer cents,
//! quantities are integer milli-units. No floats ever touch the ledger.
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Money(pub i64); // cents
impl Money {
    pub fn from_dollars(d: f64) -> Self {
        Money((d * 100.0).round() as i64)
    }
    pub fn dollars(self) -> f64 {
        self.0 as f64 / 100.0
    }
    pub fn mul_ratio(self, ratio: f64) -> Self {
        Money((self.0 as f64 * ratio).round() as i64)
    }
    pub fn checked_add(self, o: Money) -> Option<Money> {
        self.0.checked_add(o.0).map(Money)
    }
    pub fn checked_sub(self, o: Money) -> Option<Money> {
        self.0.checked_sub(o.0).map(Money)
    }
    pub fn checked_mul_qty(self, q: Qty) -> Option<Money> {
        self.0.checked_mul(q.0).map(|v| Money(v / 1000))
    }
}
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:.2}", self.dollars())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Qty(pub i64); // milli-units (1000 = 1 pc)
impl Qty {
    pub const ZERO: Qty = Qty(0);
    pub fn from_units(u: f64) -> Self {
        Qty((u * 1000.0).round() as i64)
    }
    pub fn units(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn mul_ratio(self, ratio: f64) -> Self {
        Qty((self.0 as f64 * ratio).round() as i64)
    }
    pub fn checked_add(self, o: Qty) -> Option<Qty> {
        self.0.checked_add(o.0).map(Qty)
    }
    pub fn checked_sub(self, o: Qty) -> Option<Qty> {
        self.0.checked_sub(o.0).map(Qty)
    }
}
impl std::ops::Add for Qty {
    type Output = Qty;
    fn add(self, o: Qty) -> Qty {
        Qty(self.0 + o.0)
    }
}
impl std::ops::Sub for Qty {
    type Output = Qty;
    fn sub(self, o: Qty) -> Qty {
        Qty(self.0 - o.0)
    }
}
impl std::ops::Neg for Qty {
    type Output = Qty;
    fn neg(self) -> Qty {
        Qty(-self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderType {
    Purchase,
    Sales,
    Return,
    Transfer,
    Count,
}
impl OrderType {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "purchase" => Some(Self::Purchase),
            "sales" => Some(Self::Sales),
            "return" => Some(Self::Return),
            "transfer" => Some(Self::Transfer),
            "count" => Some(Self::Count),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Purchase => "purchase",
            Self::Sales => "sales",
            Self::Return => "return",
            Self::Transfer => "transfer",
            Self::Count => "count",
        }
    }
}

/// Order state machine. Transitions are exhaustive matches in core;
/// there is no API to set an arbitrary status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderStatus {
    Draft,
    Confirmed,
    Shipped,
    Received,
    Completed,
    Cancelled,
}
impl OrderStatus {
    pub fn parse(s: &str) -> Self {
        match s {
            "confirmed" => Self::Confirmed,
            "shipped" => Self::Shipped,
            "received" => Self::Received,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            _ => Self::Draft,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Confirmed => "confirmed",
            Self::Shipped => "shipped",
            Self::Received => "received",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    OnHand,
    Reserved,
    InTransit,
}
impl Bucket {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnHand => "on_hand",
            Self::Reserved => "reserved",
            Self::InTransit => "in_transit",
        }
    }
}

/// Five permission levels. AI/MCP keys get Read+Propose only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Read,
    Propose,
    Confirm,
    Write,
    Admin,
}
impl Scope {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Read),
            "propose" => Some(Self::Propose),
            "confirm" => Some(Self::Confirm),
            "write" => Some(Self::Write),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Propose => "propose",
            Self::Confirm => "confirm",
            Self::Write => "write",
            Self::Admin => "admin",
        }
    }
}
