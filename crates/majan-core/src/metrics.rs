//! Prometheus metrics: label rules and the text exposition format.
//!
//! Labels are kept to bounded sets so a client can never grow the series
//! count: routes are templates (`/api/v1/items/{collection}`), never raw
//! paths; methods outside the standard set are `OTHER`; statuses are classes
//! (`2xx`); and a registry caps its series, folding the rest into `other`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

/// Upper bounds (seconds) of the request latency histogram.
pub const BUCKETS: [f64; 12] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
];

/// Most series a registry keeps; later label sets are counted as `other`.
pub const MAX_SERIES: usize = 4_000;

/// Longest route label kept.
const MAX_ROUTE: usize = 200;

/// The method label: standard methods as-is, anything else `OTHER`.
pub fn method_label(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "OTHER",
    }
}

/// The status class label (`2xx`); out-of-range codes are `other`.
pub fn status_class(status: u16) -> &'static str {
    match status {
        100..=199 => "1xx",
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        500..=599 => "5xx",
        _ => "other",
    }
}

/// The route label: the matched route template, or `unmatched`. Templates
/// longer than the cap are cut on a character boundary.
pub fn route_label(template: Option<&str>) -> String {
    match template {
        Some(t) if !t.is_empty() => t.chars().take(MAX_ROUTE).collect(),
        _ => "unmatched".to_owned(),
    }
}

/// Escapes a label value: backslash, double quote and newline.
pub fn escape_label(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

/// Writes the `# HELP` and `# TYPE` lines of a metric family.
pub fn family(out: &mut String, name: &str, kind: &str, help: &str) {
    let help = help.replace('\\', "\\\\").replace('\n', "\\n");
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

/// Writes one sample line.
pub fn sample(out: &mut String, name: &str, labels: &[(&str, &str)], value: f64) {
    out.push_str(name);
    if !labels.is_empty() {
        out.push('{');
        for (i, (k, v)) in labels.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{k}=\"{}\"", escape_label(v));
        }
        out.push('}');
    }
    out.push(' ');
    out.push_str(&number(value));
    out.push('\n');
}

/// A value in exposition format (`+Inf`, `NaN`, integers without a fraction).
pub fn number(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_owned()
    } else if v.is_infinite() {
        if v > 0.0 {
            "+Inf".to_owned()
        } else {
            "-Inf".to_owned()
        }
    } else if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Observations of one series: per-bucket counts (not cumulative), sum and count.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Histogram {
    pub buckets: [u64; BUCKETS.len()],
    pub sum: f64,
    pub count: u64,
}

impl Histogram {
    pub fn observe(&mut self, seconds: f64) {
        let seconds = if seconds.is_finite() && seconds > 0.0 {
            seconds
        } else {
            0.0
        };
        if let Some(i) = BUCKETS.iter().position(|b| seconds <= *b) {
            self.buckets[i] += 1;
        }
        self.sum += seconds;
        self.count += 1;
    }

    /// Writes `_bucket` (cumulative, ending with `+Inf`), `_sum` and `_count`.
    pub fn render(&self, out: &mut String, name: &str, labels: &[(&str, &str)]) {
        let bucket = format!("{name}_bucket");
        let mut running = 0u64;
        for (i, upper) in BUCKETS.iter().enumerate() {
            running += self.buckets[i];
            let le = number(*upper);
            let mut l = labels.to_vec();
            l.push(("le", &le));
            sample(out, &bucket, &l, running as f64);
        }
        let mut l = labels.to_vec();
        l.push(("le", "+Inf"));
        sample(out, &bucket, &l, self.count as f64);
        sample(out, &format!("{name}_sum"), labels, self.sum);
        sample(out, &format!("{name}_count"), labels, self.count as f64);
    }
}

/// Key of an HTTP series: route template, method label, status class.
type HttpKey = (String, &'static str, &'static str);

/// HTTP request latencies by route template, method and status class.
#[derive(Debug, Default)]
pub struct HttpRegistry {
    series: Mutex<BTreeMap<HttpKey, Histogram>>,
}

impl HttpRegistry {
    pub const fn new() -> Self {
        Self {
            series: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn observe(&self, route: Option<&str>, method: &str, status: u16, seconds: f64) {
        let mut key = (
            route_label(route),
            method_label(method),
            status_class(status),
        );
        let mut series = self.series.lock().unwrap_or_else(|e| e.into_inner());
        if !series.contains_key(&key) && series.len() >= MAX_SERIES {
            key.0 = "other".to_owned();
        }
        series.entry(key).or_default().observe(seconds);
    }

    /// Writes the `majan_http_request_duration_seconds` family.
    pub fn render(&self, out: &mut String) {
        let name = "majan_http_request_duration_seconds";
        family(
            out,
            name,
            "histogram",
            "API request latency by route template, method and status class; _count is the request count.",
        );
        let series = self.series.lock().unwrap_or_else(|e| e.into_inner());
        for ((route, method, status), h) in series.iter() {
            h.render(
                out,
                name,
                &[("route", route), ("method", method), ("status", status)],
            );
        }
    }

    pub fn len(&self) -> usize {
        self.series.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Days request logs are kept, from `MAJAN_REQUEST_LOG_DAYS`: default 14,
/// `0` turns the log off, values above ten years are capped.
pub fn log_retention_days(raw: Option<&str>) -> u32 {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => 14,
        Some(s) => s.parse::<u32>().map(|d| d.min(3_650)).unwrap_or(14),
    }
}

/// A status filter for the request log: an exact code (`404`), a class
/// (`4xx`) or `error` (400 and above), as an inclusive range.
pub fn status_filter(raw: &str) -> Option<(i32, i32)> {
    let s = raw.trim().to_ascii_lowercase();
    if s == "error" {
        return Some((400, 599));
    }
    if let Some(d) = s.strip_suffix("xx")
        && d.len() == 1
        && let Some(n) = d.chars().next().and_then(|c| c.to_digit(10))
        && (1..=5).contains(&n)
    {
        let n = n as i32 * 100;
        return Some((n, n + 99));
    }
    match s.parse::<i32>() {
        Ok(n) if (100..=599).contains(&n) => Some((n, n)),
        _ => None,
    }
}

/// Whether an actor filter has the shape the log stores: `public`, or
/// `admin:<id>`, `user:<id>`, `key:<id>`.
pub fn valid_actor(raw: &str) -> bool {
    if raw == "public" {
        return true;
    }
    match raw.split_once(':') {
        Some(("admin" | "user" | "key", id)) => {
            !id.is_empty() && id.len() <= 19 && id.bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_bounded() {
        assert_eq!(method_label("GET"), "GET");
        assert_eq!(method_label("PROPFIND"), "OTHER");
        assert_eq!(method_label("get"), "OTHER");
        assert_eq!(status_class(204), "2xx");
        assert_eq!(status_class(404), "4xx");
        assert_eq!(status_class(503), "5xx");
        assert_eq!(status_class(99), "other");
        assert_eq!(status_class(600), "other");
        assert_eq!(route_label(None), "unmatched");
        assert_eq!(route_label(Some("")), "unmatched");
        assert_eq!(
            route_label(Some("/api/v1/items/{collection}")),
            "/api/v1/items/{collection}"
        );
        assert_eq!(route_label(Some(&"é".repeat(500))).chars().count(), 200);
    }

    #[test]
    fn escapes_label_values() {
        assert_eq!(escape_label(r#"a\b"c"#), r#"a\\b\"c"#);
        assert_eq!(escape_label("a\nb"), "a\\nb");
        let mut out = String::new();
        sample(&mut out, "m", &[("route", "x\"y")], 1.0);
        assert_eq!(out, "m{route=\"x\\\"y\"} 1\n");
    }

    #[test]
    fn numbers() {
        assert_eq!(number(3.0), "3");
        assert_eq!(number(0.25), "0.25");
        assert_eq!(number(f64::INFINITY), "+Inf");
        assert_eq!(number(f64::NAN), "NaN");
    }

    #[test]
    fn histogram_is_cumulative_with_inf_sum_and_count() {
        let mut h = Histogram::default();
        h.observe(0.003);
        h.observe(0.2);
        h.observe(100.0);
        h.observe(-1.0);
        let mut out = String::new();
        h.render(&mut out, "d", &[("route", "/r")]);
        assert!(
            out.contains("d_bucket{route=\"/r\",le=\"0.005\"} 2\n"),
            "{out}"
        );
        assert!(out.contains("d_bucket{route=\"/r\",le=\"0.1\"} 2\n"));
        assert!(out.contains("d_bucket{route=\"/r\",le=\"0.25\"} 3\n"));
        assert!(out.contains("d_bucket{route=\"/r\",le=\"30\"} 3\n"));
        assert!(out.contains("d_bucket{route=\"/r\",le=\"+Inf\"} 4\n"));
        assert!(out.contains("d_sum{route=\"/r\"} 100.203\n"));
        assert!(out.contains("d_count{route=\"/r\"} 4\n"));
        // Buckets come in increasing order.
        let first = out.find("le=\"0.005\"").unwrap();
        let inf = out.find("le=\"+Inf\"").unwrap();
        assert!(first < inf);
    }

    #[test]
    fn registry_groups_by_template_method_and_class() {
        let r = HttpRegistry::new();
        r.observe(Some("/api/v1/items/{collection}"), "GET", 200, 0.01);
        r.observe(Some("/api/v1/items/{collection}"), "GET", 201, 0.02);
        r.observe(Some("/api/v1/items/{collection}"), "GET", 404, 0.02);
        r.observe(Some("/api/v1/x/{*path}"), "BREW", 418, 0.02);
        assert_eq!(r.len(), 3);
        let mut out = String::new();
        r.render(&mut out);
        assert!(out.starts_with("# HELP majan_http_request_duration_seconds "));
        assert!(out.contains("# TYPE majan_http_request_duration_seconds histogram\n"));
        assert!(out.contains(
            "majan_http_request_duration_seconds_count{route=\"/api/v1/items/{collection}\",method=\"GET\",status=\"2xx\"} 2\n"
        ));
        assert!(out.contains("method=\"OTHER\",status=\"4xx\"} 1\n"));
    }

    #[test]
    fn registry_caps_series() {
        let r = HttpRegistry::new();
        for i in 0..(MAX_SERIES + 50) {
            r.observe(Some(&format!("/r{i}")), "GET", 200, 0.01);
        }
        assert_eq!(r.len(), MAX_SERIES + 1);
        let mut out = String::new();
        r.render(&mut out);
        assert!(out.contains("route=\"other\",method=\"GET\",status=\"2xx\"} 50\n"));
    }

    #[test]
    fn retention_days() {
        assert_eq!(log_retention_days(None), 14);
        assert_eq!(log_retention_days(Some("")), 14);
        assert_eq!(log_retention_days(Some("0")), 0);
        assert_eq!(log_retention_days(Some(" 30 ")), 30);
        assert_eq!(log_retention_days(Some("-3")), 14);
        assert_eq!(log_retention_days(Some("99999")), 3_650);
    }

    #[test]
    fn status_filters() {
        assert_eq!(status_filter("404"), Some((404, 404)));
        assert_eq!(status_filter("4xx"), Some((400, 499)));
        assert_eq!(status_filter("5XX"), Some((500, 599)));
        assert_eq!(status_filter("error"), Some((400, 599)));
        assert_eq!(status_filter("6xx"), None);
        assert_eq!(status_filter("700"), None);
        assert_eq!(status_filter("abc"), None);
        assert_eq!(status_filter("xx"), None);
    }

    #[test]
    fn actor_filters() {
        assert!(valid_actor("public"));
        assert!(valid_actor("admin:1"));
        assert!(valid_actor("user:42"));
        assert!(valid_actor("key:7"));
        assert!(!valid_actor("key:"));
        assert!(!valid_actor("key:abc"));
        assert!(!valid_actor("root:1"));
        assert!(!valid_actor("admin:1' OR 1=1"));
    }
}
