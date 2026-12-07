//! Geographic filters on `geo_point` fields (a JSON `{lat, lng}` value):
//! `_within_radius {lat, lng, km}` and `_within_box {south, west, north,
//! east}`. No PostGIS: the SQL compiler computes the same great-circle
//! distance as [`distance_km`], and in-memory checks (flows, realtime) use
//! these functions.

use serde_json::Value;

use crate::error::{CoreError, CoreResult};

/// Map tiles when none are configured.
pub const DEFAULT_TILES: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";

/// A tile URL template: https, with `{z}`, `{x}` and `{y}`, and no quotes,
/// spaces or other placeholders.
pub fn valid_tiles(t: &str) -> bool {
    let rest = t.replace("{z}", "").replace("{x}", "").replace("{y}", "");
    t.starts_with("https://")
        && ["{z}", "{x}", "{y}"].iter().all(|p| t.contains(p))
        && t.len() <= 300
        && url::Url::parse(&rest).is_ok_and(|u| u.host_str().is_some())
        && !rest
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '{' | '}' | '\\'))
}

/// Mean Earth radius (IUGG), in kilometres.
pub const EARTH_KM: f64 = 6371.0088;
/// The largest radius a filter may ask for (half the circumference).
pub const MAX_KM: f64 = 20_016.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle {
    pub lat: f64,
    pub lng: f64,
    pub km: f64,
}

/// A box; `west > east` crosses the antimeridian.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bbox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

fn bad(field: &str, m: &str) -> CoreError {
    CoreError::InvalidFilter(format!("`{field}`: {m}"))
}

fn num(v: &Value, key: &str, range: std::ops::RangeInclusive<f64>, field: &str) -> CoreResult<f64> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite() && range.contains(x))
        .ok_or_else(|| {
            bad(
                field,
                &format!("`{key}` must be a number in {}..{}", range.start(), range.end()),
            )
        })
}

fn exact_keys(v: &Value, keys: &[&str], field: &str) -> CoreResult<()> {
    let o = v.as_object().ok_or_else(|| bad(field, "expects an object"))?;
    if o.len() != keys.len() || !keys.iter().all(|k| o.contains_key(*k)) {
        return Err(bad(field, &format!("expects exactly {}", keys.join(", "))));
    }
    Ok(())
}

impl Circle {
    pub fn parse(v: &Value, field: &str) -> CoreResult<Self> {
        exact_keys(v, &["lat", "lng", "km"], field)?;
        let km = num(v, "km", 0.0..=MAX_KM, field)?;
        if km <= 0.0 {
            return Err(bad(field, "`km` must be above 0"));
        }
        Ok(Self {
            lat: num(v, "lat", -90.0..=90.0, field)?,
            lng: num(v, "lng", -180.0..=180.0, field)?,
            km,
        })
    }
}

impl Bbox {
    pub fn parse(v: &Value, field: &str) -> CoreResult<Self> {
        exact_keys(v, &["south", "west", "north", "east"], field)?;
        let b = Self {
            south: num(v, "south", -90.0..=90.0, field)?,
            west: num(v, "west", -180.0..=180.0, field)?,
            north: num(v, "north", -90.0..=90.0, field)?,
            east: num(v, "east", -180.0..=180.0, field)?,
        };
        if b.south > b.north {
            return Err(bad(field, "`south` must not be above `north`"));
        }
        Ok(b)
    }
}

/// The `{lat, lng}` of a stored value.
pub fn point(v: &Value) -> Option<(f64, f64)> {
    let lat = v.get("lat")?.as_f64()?;
    let lng = v.get("lng")?.as_f64()?;
    Some((lat, lng))
}

/// Great-circle distance (haversine).
pub fn distance_km(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lng2 - lng1).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * EARTH_KM * h.sqrt().min(1.0).asin()
}

pub fn within_radius(v: &Value, c: &Circle) -> bool {
    point(v).is_some_and(|(lat, lng)| distance_km(c.lat, c.lng, lat, lng) <= c.km)
}

pub fn within_box(v: &Value, b: &Bbox) -> bool {
    point(v).is_some_and(|(lat, lng)| {
        let lng_ok = if b.west <= b.east {
            (b.west..=b.east).contains(&lng)
        } else {
            lng >= b.west || lng <= b.east
        };
        (b.south..=b.north).contains(&lat) && lng_ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_strictly() {
        assert!(Circle::parse(&json!({"lat": 24.7, "lng": 46.7, "km": 5}), "loc").is_ok());
        for v in [
            json!({"lat": 91, "lng": 0, "km": 1}),
            json!({"lat": 0, "lng": 181, "km": 1}),
            json!({"lat": 0, "lng": 0, "km": 0}),
            json!({"lat": 0, "lng": 0, "km": 30000}),
            json!({"lat": 0, "lng": 0}),
            json!({"lat": 0, "lng": 0, "km": 1, "x": 1}),
            json!({"lat": "0", "lng": 0, "km": 1}),
            json!([1, 2, 3]),
        ] {
            assert!(Circle::parse(&v, "loc").is_err(), "{v}");
        }
        assert!(Bbox::parse(&json!({"south": 10, "west": 170, "north": 20, "east": -170}), "loc").is_ok());
        assert!(Bbox::parse(&json!({"south": 20, "west": 0, "north": 10, "east": 1}), "loc").is_err());
    }

    #[test]
    fn checks_tile_templates() {
        assert!(valid_tiles(DEFAULT_TILES));
        assert!(valid_tiles("https://tiles.example.com/{z}/{x}/{y}@2x.png?key=abc"));
        for t in [
            "http://t.example.com/{z}/{x}/{y}.png",
            "https://t.example.com/{z}/{x}.png",
            "https://t.example.com/{z}/{x}/{y}/{s}.png",
            "https://t.example.com/{z}/{x}/{y}\"onerror=x",
            "javascript:{z}{x}{y}",
        ] {
            assert!(!valid_tiles(t), "{t}");
        }
    }

    #[test]
    fn measures_and_contains() {
        // Riyadh to Jeddah is about 845 km.
        let d = distance_km(24.7136, 46.6753, 21.4858, 39.1925);
        assert!((d - 845.0).abs() < 10.0, "{d}");
        let riyadh = json!({"lat": 24.7136, "lng": 46.6753});
        assert!(within_radius(
            &riyadh,
            &Circle {
                lat: 24.7,
                lng: 46.7,
                km: 5.0
            }
        ));
        assert!(!within_radius(
            &riyadh,
            &Circle {
                lat: 21.49,
                lng: 39.19,
                km: 500.0
            }
        ));
        assert!(!within_radius(
            &json!(null),
            &Circle {
                lat: 0.0,
                lng: 0.0,
                km: 1.0
            }
        ));
        let b = Bbox {
            south: 20.0,
            west: 40.0,
            north: 30.0,
            east: 50.0,
        };
        assert!(within_box(&riyadh, &b));
        let across = Bbox {
            south: -10.0,
            west: 170.0,
            north: 10.0,
            east: -170.0,
        };
        assert!(within_box(&json!({"lat": 0, "lng": 179.5}), &across));
        assert!(within_box(&json!({"lat": 0, "lng": -175}), &across));
        assert!(!within_box(&json!({"lat": 0, "lng": 0}), &across));
    }
}
