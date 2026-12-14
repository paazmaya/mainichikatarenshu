//! Finnish spot electricity price retrieval helpers.
//!
//! Prices come from the [porssisahko.net](https://porssisahko.net/api) v2 API,
//! which reports the 15-minute (quarter-hour) price in cents per kilowatt-hour
//! (c/kWh), VAT included. The dashboard uses `/v2/latest-prices.json`.

use chrono::{DateTime, Utc};
use core::fmt::Write;
use heapless::String;
use serde::de::{Error as _, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;

/// Host name of the price API.
pub const PRICE_API_HOST: &str = "api.porssisahko.net";

/// Duration of one spot-price interval (15 minutes) in seconds.
const PRICE_SLOT_SECS: i64 = 15 * 60;

/// Twelve hours of quarter-hour intervals.
pub const SLOTS: usize = 48;

/// Prices in thousandths of a cent, in chronological order from a UTC slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forecast {
    start: i64,
    pub(crate) slots: [Option<i32>; SLOTS],
}

fn slot(now: DateTime<Utc>) -> i64 {
    now.timestamp().div_euclid(PRICE_SLOT_SECS)
}

impl Forecast {
    /// Whether every quote has expired.
    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    /// Shift surviving quotes into the current window even when offline.
    pub fn advance(&mut self, now: DateTime<Utc>) -> bool {
        let delta = slot(now) - self.start;
        if delta == 0 {
            return false;
        }
        let shift = usize::try_from(delta).unwrap_or(SLOTS).min(SLOTS);
        self.slots.rotate_left(shift);
        self.slots[SLOTS - shift..].fill(None);
        self.start = slot(now);
        true
    }

    pub(crate) fn ceiling(&self) -> Option<i32> {
        self.slots
            .iter()
            .flatten()
            .max()
            .map(|&peak| (peak.max(1) as u32).div_ceil(1000) as i32)
    }

    /// The current price for serial diagnostics.
    pub fn current(&self) -> Option<Price> {
        self.slots[0].map(|n| Price::from_tenths_c_kwh((n + n.signum() * 50) / 100))
    }
}

struct Window(i64);

impl<'de> Visitor<'de> for Window {
    type Value = Forecast;

    fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("an array of quarter-hour prices")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Forecast, A::Error> {
        #[derive(Deserialize)]
        struct Quote<'a> {
            #[serde(rename = "startDate")]
            start: DateTime<Utc>,
            #[serde(borrow)]
            price: &'a RawValue,
        }
        let mut forecast = Forecast {
            start: self.0,
            slots: [None; SLOTS],
        };
        while let Some(quote) = seq.next_element::<Quote>()? {
            let index = slot(quote.start) - self.0;
            if !(0..SLOTS as i64).contains(&index) {
                continue;
            }
            let value = parse_decimal(quote.price.get(), 3)
                .filter(|n| n.unsigned_abs() <= 99_999_000)
                .ok_or_else(|| A::Error::custom("invalid price or scale exceeds five digits"))?;
            let cell = &mut forecast.slots[index as usize];
            if quote.start.timestamp() % PRICE_SLOT_SECS != 0 || cell.replace(value).is_some() {
                return Err(A::Error::custom("misaligned or duplicate price"));
            }
        }
        if forecast.ceiling().is_none() {
            return Err(A::Error::custom("no prices in requested window"));
        }
        Ok(forecast)
    }
}

/// Read one quote at a time without storing the full batch as parsed JSON.
pub fn parse_forecast(body: &str, now: DateTime<Utc>) -> serde_json::Result<Forecast> {
    #[derive(Deserialize)]
    struct Batch<'a> {
        #[serde(borrow)]
        prices: &'a RawValue,
    }
    let batch: Batch<'_> = serde_json::from_str(body)?;
    let mut prices = serde_json::Deserializer::from_str(batch.prices.get());
    serde::Deserializer::deserialize_seq(&mut prices, Window(slot(now)))
}

/// An electricity price, stored in tenths of a cent per kWh to avoid floats.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Price {
    tenths_c_kwh: i32,
}

impl Price {
    /// A price of `tenths_c_kwh / 10` c/kWh.
    pub const fn from_tenths_c_kwh(tenths_c_kwh: i32) -> Self {
        Self { tenths_c_kwh }
    }

    /// The price in tenths of a cent per kWh.
    pub const fn tenths_c_kwh(self) -> i32 {
        self.tenths_c_kwh
    }

    /// Format with one decimal, e.g. `"12.4 c/kWh"` or `"-0.5 c/kWh"`.
    pub fn format(self) -> String<16> {
        let mut text = String::new();
        let sign = if self.tenths_c_kwh < 0 { "-" } else { "" };
        let tenths = self.tenths_c_kwh.unsigned_abs();
        // Values beyond ±99 999 999.9 c/kWh do not fit and are truncated.
        let _ = write!(text, "{sign}{}.{} c/kWh", tenths / 10, tenths % 10);
        text
    }
}

/// Tracks which 15-minute UTC price slot has been delivered to the display.
#[derive(Default)]
pub struct PriceUpdates {
    last_delivered_slot: Option<i64>,
}

impl PriceUpdates {
    /// Whether the current 15-minute interval still needs a price update.
    pub fn needs_price(&self, now: DateTime<Utc>) -> bool {
        self.last_delivered_slot != Some(slot(now))
    }

    /// Deliver a price and mark its 15-minute slot complete only if delivery succeeds.
    pub fn deliver<E>(
        &mut self,
        prices: Forecast,
        publish: impl FnOnce(Forecast) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = prices.start;
        publish(prices)?;
        self.last_delivered_slot = Some(start);
        Ok(())
    }
}

/// Extract a decimal price from a `price.json` body or full HTTP response.
///
/// Scientific notation is not supported.
pub fn parse_price_response(body: &str) -> Option<Price> {
    #[derive(Deserialize)]
    struct PriceDocument<'a> {
        #[serde(borrow)]
        price: &'a RawValue,
    }

    let body = if body.starts_with("HTTP/") {
        let response = crate::http::parse_response(body.as_bytes()).ok()?;
        if !response.is_success() {
            return None;
        }
        core::str::from_utf8(response.body).ok()?
    } else {
        body
    };
    let document: PriceDocument<'_> = serde_json::from_str(body).ok()?;
    parse_decimal(document.price.get(), 1).map(Price::from_tenths_c_kwh)
}

/// Fixed-point conversion, rounding half away from zero.
fn parse_decimal(text: &str, places: usize) -> Option<i32> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut magnitude: i32 = whole.parse().ok()?;
    let mut fraction_digits = fraction.bytes().map(|byte| i32::from(byte - b'0'));
    for _ in 0..places {
        magnitude = magnitude
            .checked_mul(10)?
            .checked_add(fraction_digits.next().unwrap_or(0))?;
    }
    let round_up = fraction_digits.next().unwrap_or(0) >= 5;
    let magnitude = magnitude.checked_add(i32::from(round_up))?;
    Some(if negative { -magnitude } else { magnitude })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn formats_prices_with_unit() {
        assert_eq!(Price::from_tenths_c_kwh(124).format(), "12.4 c/kWh");
        assert_eq!(Price::from_tenths_c_kwh(-5).format(), "-0.5 c/kWh");
        assert_eq!(Price::from_tenths_c_kwh(0).format(), "0.0 c/kWh");
    }

    #[test]
    fn parses_api_response_in_cents_per_kwh() {
        let price = |body| parse_price_response(body).map(Price::tenths_c_kwh);
        assert_eq!(price(r#"{"price":11.972}"#), Some(120));
        assert_eq!(price(r#"{"price": 8.94}"#), Some(89));
        assert_eq!(price(r#"{"price":-1.25}"#), Some(-13));
        assert_eq!(price(r#"{"price":-0.04}"#), Some(0));
        assert_eq!(price(r#"{"price":3}"#), Some(30));
        assert_eq!(
            price("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"price\":0.5}"),
            Some(5)
        );
    }

    #[test]
    fn rejects_missing_or_malformed_prices() {
        for body in [
            "",
            "<html>301 Moved Permanently</html>",
            r#"{"price":null}"#,
            r#"{"price":"1.5"}"#,
            r#"{"price":.5}"#,
            r#"{"price":1.2.3}"#,
            r#"{"price":1oops}"#,
            r#"{"price":1}garbage"#,
            r#"{"other":{"price":1}}"#,
            r#"{"price":1,"price":2}"#,
            "HTTP/1.1 200 OK\r\nX-Price: \"price\":1\r\n\r\n{}",
            "HTTP/1.1 500 Error\r\n\r\n{\"price\":1}",
        ] {
            assert_eq!(parse_price_response(body), None, "{body}");
        }
    }

    #[test]
    fn window_aligns_reversed_quotes_and_expires_offline() {
        let now = Utc.with_ymd_and_hms(2026, 11, 20, 23, 59, 59).unwrap();
        let mut prices = parse_forecast(
            r#"{"prices":[
            {"startDate":"2026-11-21T11:45:00Z","price":80},
            {"startDate":"2026-11-21T11:30:00Z","price":5.001},
            {"startDate":"2026-11-21T00:00:00Z","price":0},
            {"startDate":"2026-11-20T23:45:00.000Z","price":-1.25}
        ]}"#,
            now,
        )
        .unwrap();
        assert_eq!(prices.ceiling(), Some(6));
        assert_eq!(&prices.slots[..3], &[Some(-1250), Some(0), None]);
        assert_eq!(prices.slots[47], Some(5001));
        assert!(!prices.advance(now));
        assert!(!prices.is_empty());
        assert!(prices.advance(now + chrono::Duration::seconds(1)));
        assert_eq!(prices.slots[0], Some(0));
        assert_eq!(prices.slots[47], None);
        assert!(prices.advance(now + chrono::Duration::hours(13)));
        assert_eq!(prices.ceiling(), None);
        assert!(prices.is_empty());
        assert!(parse_forecast(r#"{"prices":[]}"#, now).is_err());
    }

    #[test]
    fn rejects_invalid_or_ambiguous_price_windows() {
        let now = Utc.with_ymd_and_hms(2026, 11, 20, 10, 0, 0).unwrap();
        for body in [
            r#"{"prices":{}}"#,
            r#"{"prices":[{"startDate":"2026-11-20T10:00:00Z","price":null}]}"#,
            r#"{"prices":[{"startDate":"2026-11-20T10:00:00Z","price":100000}]}"#,
            r#"{"prices":[{"startDate":"2026-11-20T10:01:00Z","price":1}]}"#,
            r#"{"prices":[{"startDate":"2026-11-20T10:00:00Z","price":1},{"startDate":"2026-11-20T12:00:00+02:00","price":2}]}"#,
        ] {
            assert!(parse_forecast(body, now).is_err(), "{body}");
        }
    }

    #[test]
    fn failed_delivery_remains_due_until_published() {
        let now = Utc.with_ymd_and_hms(2026, 11, 20, 10, 0, 0).unwrap();
        let same_quarter = Utc.with_ymd_and_hms(2026, 11, 20, 10, 14, 59).unwrap();
        let next_quarter = Utc.with_ymd_and_hms(2026, 11, 20, 10, 15, 0).unwrap();
        let mut updates = PriceUpdates::default();
        let price = Forecast {
            start: slot(now),
            slots: [Some(12300); SLOTS],
        };
        assert!(updates.needs_price(now));
        assert_eq!(updates.deliver(price.clone(), |_| Err("full")), Err("full"));
        assert!(updates.needs_price(now));
        updates
            .deliver(price, |window| {
                assert_eq!(window.current().unwrap().format(), "12.3 c/kWh");
                Ok::<_, ()>(())
            })
            .unwrap();
        assert!(!updates.needs_price(same_quarter));
        assert!(updates.needs_price(next_quarter));
    }

    #[test]
    fn repeated_helsinki_hour_uses_distinct_utc_slots() {
        let first = Utc.with_ymd_and_hms(2026, 10, 25, 0, 30, 0).unwrap();
        let second = Utc.with_ymd_and_hms(2026, 10, 25, 1, 30, 0).unwrap();
        let mut updates = PriceUpdates::default();
        updates
            .deliver(
                Forecast {
                    start: slot(first),
                    slots: [Some(-1); SLOTS],
                },
                |_| Ok::<_, ()>(()),
            )
            .unwrap();
        assert!(updates.needs_price(second));
    }
}
