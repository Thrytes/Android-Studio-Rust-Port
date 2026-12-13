//! Parser for the JSON that Android's Jetpack Benchmark and Macrobenchmark
//! libraries write to `benchmarkData.json`.
//!
//! The file is a JSON object with a `benchmarks` array; each entry names a
//! benchmark method and carries a `metrics` map such as `timeNs` or
//! `frameDurationCpuMs`, with summary statistics, percentiles and the raw
//! per-run values. This module reads that subset with a small hand-rolled JSON
//! reader so the IDE can show results and flag regressions without pulling in
//! serde. Malformed input returns `Err`; nothing here panics on bad data.

/// One measured metric of a benchmark, e.g. `timeNs`.
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: String,
    pub minimum: Option<f64>,
    pub median: Option<f64>,
    pub maximum: Option<f64>,
    pub p50: Option<f64>,
    pub p90: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    pub runs: Vec<f64>,
}

/// One benchmark entry: the method name plus every metric it reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Benchmark {
    pub name: String,
    pub class: Option<String>,
    pub test: Option<String>,
    pub metrics: Vec<Metric>,
}

/// A median change between two runs of the same benchmark metric.
///
/// `delta_percent` is the change of `new_median` relative to `old_median`, so
/// positive means slower (a regression) and negative means faster.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub benchmark: String,
    pub metric: String,
    pub old_median: f64,
    pub new_median: f64,
    pub delta_percent: f64,
    pub regression: bool,
}

/// A median change above this percentage is treated as a regression.
const REGRESSION_THRESHOLD_PERCENT: f64 = 5.0;

/// Guard against pathological nesting so a hostile file cannot overflow the
/// stack of the recursive reader.
const MAX_DEPTH: usize = 128;

/// Parse the `benchmarks` array out of `benchmarkData.json`.
///
/// Each benchmark needs a string `name`; `className`, `test` and `metrics` are
/// optional. A metric object may carry `minimum`, `median`, `maximum`, a
/// `percentiles` object with `P50`/`P90`/`P95`/`P99`, and `runs` as an array of
/// numbers. Unknown fields (such as `context`) are skipped. Returns `Err` for
/// malformed JSON or a wrong shape, never panics.
pub fn parse(json: &str) -> Result<Vec<Benchmark>, String> {
    let document = Reader::new(json).parse_document()?;
    let Json::Object(fields) = document else {
        return Err("benchmarkData.json must be a JSON object".to_string());
    };
    let benchmarks = member(&fields, "benchmarks")
        .ok_or_else(|| "missing \"benchmarks\" array".to_string())?;
    let Json::Array(entries) = benchmarks else {
        return Err("\"benchmarks\" must be an array".to_string());
    };
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| parse_benchmark(entry, index))
        .collect()
}

/// Compare two parsed runs, one metric at a time.
///
/// Entries are matched by benchmark name and then by metric name; anything
/// present on only one side, or without a median, is skipped. Results keep the
/// order of `old`. A median that grew by more than 5 percent is marked as a
/// regression.
pub fn compare(old: &[Benchmark], new: &[Benchmark]) -> Vec<Comparison> {
    let mut comparisons = Vec::new();
    for old_benchmark in old {
        let Some(new_benchmark) = new.iter().find(|b| b.name == old_benchmark.name) else {
            continue;
        };
        for old_metric in &old_benchmark.metrics {
            let Some(new_metric) = new_benchmark
                .metrics
                .iter()
                .find(|m| m.name == old_metric.name)
            else {
                continue;
            };
            let (Some(old_median), Some(new_median)) = (old_metric.median, new_metric.median)
            else {
                continue;
            };
            let delta_percent = if old_median == 0.0 {
                if new_median == 0.0 {
                    0.0
                } else {
                    f64::INFINITY
                }
            } else {
                (new_median - old_median) / old_median * 100.0
            };
            comparisons.push(Comparison {
                benchmark: old_benchmark.name.clone(),
                metric: old_metric.name.clone(),
                old_median,
                new_median,
                delta_percent,
                regression: delta_percent > REGRESSION_THRESHOLD_PERCENT,
            });
        }
    }
    comparisons
}

/// Format a duration in milliseconds for display: `"12.34 ms"`, and
/// `"1.20 s"` once the value reaches one second.
pub fn format_ms(value: f64) -> String {
    if value.abs() >= 1000.0 {
        format!("{:.2} s", value / 1000.0)
    } else {
        format!("{:.2} ms", value)
    }
}

/// One benchmark entry as read from the JSON tree.
fn parse_benchmark(value: &Json, index: usize) -> Result<Benchmark, String> {
    let Json::Object(fields) = value else {
        return Err(format!("benchmark #{index} is not an object"));
    };
    let name = match member(&fields, "name") {
        Some(Json::String(name)) => name.clone(),
        Some(_) => return Err(format!("benchmark #{index}: \"name\" is not a string")),
        None => return Err(format!("benchmark #{index}: missing \"name\"")),
    };
    let class = optional_string(&fields, "className", index)?;
    let test = optional_string(&fields, "test", index)?;
    let metrics = match member(&fields, "metrics") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Object(entries)) => entries
            .iter()
            .map(|(metric_name, metric_value)| parse_metric(metric_name, metric_value, index))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(format!("benchmark #{index}: \"metrics\" is not an object")),
    };
    Ok(Benchmark {
        name,
        class,
        test,
        metrics,
    })
}

/// One metric object, e.g. `"timeNs": { "median": 12.5, "runs": [...] }`.
fn parse_metric(name: &str, value: &Json, benchmark_index: usize) -> Result<Metric, String> {
    let context = format!("benchmark #{benchmark_index}, metric \"{name}\"");
    let Json::Object(fields) = value else {
        return Err(format!("{context} is not an object"));
    };
    let percentiles = match member(&fields, "percentiles") {
        None | Some(Json::Null) => None,
        Some(Json::Object(entries)) => Some(entries.as_slice()),
        Some(_) => return Err(format!("{context}: \"percentiles\" is not an object")),
    };
    let runs = match member(&fields, "runs") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(values)) => values
            .iter()
            .map(|value| match value {
                Json::Number(number) => Ok(*number),
                _ => Err(format!("{context}: \"runs\" contains a non-number")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(format!("{context}: \"runs\" is not an array")),
    };
    Ok(Metric {
        name: name.to_string(),
        minimum: optional_number(&fields, "minimum", &context)?,
        median: optional_number(&fields, "median", &context)?,
        maximum: optional_number(&fields, "maximum", &context)?,
        p50: percentile(percentiles, "P50", &context)?,
        p90: percentile(percentiles, "P90", &context)?,
        p95: percentile(percentiles, "P95", &context)?,
        p99: percentile(percentiles, "P99", &context)?,
        runs,
    })
}

/// First value stored under `name`, if the object has it.
fn member<'a>(fields: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// An optional string field; `null` counts as absent.
fn optional_string(
    fields: &[(String, Json)],
    name: &str,
    index: usize,
) -> Result<Option<String>, String> {
    match member(fields, name) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("benchmark #{index}: \"{name}\" is not a string")),
    }
}

/// An optional number field; `null` counts as absent.
fn optional_number(
    fields: &[(String, Json)],
    name: &str,
    context: &str,
) -> Result<Option<f64>, String> {
    match member(fields, name) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Number(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{context}: \"{name}\" is not a number")),
    }
}

/// One percentile, absent when the metric has no `percentiles` object.
fn percentile(
    percentiles: Option<&[(String, Json)]>,
    name: &str,
    context: &str,
) -> Result<Option<f64>, String> {
    match percentiles {
        Some(fields) => optional_number(fields, name, context),
        None => Ok(None),
    }
}

/// The parsed JSON tree, only as much as benchmarkData.json needs.
enum Json {
    Null,
    /// `true`/`false`; the value itself is never needed, only consumed.
    Bool,
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// Recursive-descent reader for standard JSON.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    /// Parse the whole input as one JSON value, rejecting trailing garbage.
    fn parse_document(mut self) -> Result<Json, String> {
        self.skip_ws();
        let value = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.error("trailing characters after the JSON document"));
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err(self.error("JSON nesting is too deep"));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => self.parse_string().map(Json::String),
            Some(b't') => self.parse_literal("true", Json::Bool),
            Some(b'f') => self.parse_literal("false", Json::Bool),
            Some(b'n') => self.parse_literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(_) => Err(self.error("expected a JSON value")),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value(depth + 1)?;
            fields.push((key, value));
            self.skip_ws();
            match self.next() {
                Some(b',') => {}
                Some(b'}') => break,
                Some(_) => return Err(self.error("expected ',' or '}' in object")),
                None => return Err(self.error("unterminated object")),
            }
        }
        Ok(Json::Object(fields))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut values = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(values));
        }
        loop {
            values.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            match self.next() {
                Some(b',') => {}
                Some(b']') => break,
                Some(_) => return Err(self.error("expected ',' or ']' in array")),
                None => return Err(self.error("unterminated array")),
            }
        }
        Ok(Json::Array(values))
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let digits = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits {
                return Err(self.error("invalid number"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let digits = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits {
                return Err(self.error("invalid number"));
            }
        }
        let token = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.error("invalid number"))?;
        let value: f64 = token.parse().map_err(|_| self.error("invalid number"))?;
        if !value.is_finite() {
            return Err(self.error("number out of range"));
        }
        Ok(Json::Number(value))
    }

    /// Parse one double-quoted JSON string, decoding its escapes.
    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = self
                .next()
                .ok_or_else(|| self.error("unterminated string"))?;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escape = self
                        .next()
                        .ok_or_else(|| self.error("unterminated escape"))?;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let ch = self.parse_unicode_escape()?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(self.error("invalid escape sequence")),
                    }
                }
                0x00..=0x1F => return Err(self.error("control character in string")),
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| self.error("string is not valid UTF-8"))
    }

    /// Decode `\uXXXX`, pairing surrogate halves when present.
    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let first = self.parse_hex4()?;
        let code = if (0xD800..=0xDBFF).contains(&first) {
            if self.next() != Some(b'\\') || self.next() != Some(b'u') {
                return Err(self.error("high surrogate without a low surrogate"));
            }
            let second = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return Err(self.error("invalid low surrogate"));
            }
            0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
        } else {
            first
        };
        char::from_u32(code).ok_or_else(|| self.error("invalid unicode escape"))
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self
                .next()
                .ok_or_else(|| self.error("unterminated unicode escape"))?;
            let digit = (byte as char)
                .to_digit(16)
                .ok_or_else(|| self.error("invalid unicode escape"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_literal(&mut self, literal: &str, value: Json) -> Result<Json, String> {
        if self.bytes[self.pos..].starts_with(literal.as_bytes()) {
            self.pos += literal.len();
            Ok(value)
        } else {
            Err(self.error("invalid literal"))
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.next() {
            Some(actual) if actual == expected => Ok(()),
            _ => Err(self.error(&format!("expected '{}'", expected as char))),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn error(&self, message: &str) -> String {
        format!("invalid JSON at byte {}: {message}", self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trimmed-down but realistic benchmarkData.json from a Macrobenchmark
    /// run: a context block to skip, two benchmarks, percentiles on one metric.
    const SAMPLE: &str = r#"{
  "context": {
    "build": {
      "model": "Pixel 6",
      "manufacturer": "Google",
      "version": { "sdk": 33, "release": "13" }
    },
    "cpuCoreCount": 8,
    "profilingMode": "advanced"
  },
  "benchmarks": [
    {
      "name": "sortList",
      "className": "com.example.benchmark.SortBenchmark",
      "test": "sortList",
      "metrics": {
        "timeNs": {
          "minimum": 1048576.0,
          "maximum": 3145728.0,
          "median": 1572864.0,
          "runs": [1048576.0, 1572864.0, 3145728.0]
        }
      }
    },
    {
      "name": "scrollFeed",
      "className": "com.example.benchmark.FeedBenchmark",
      "test": "scrollFeed",
      "metrics": {
        "frameDurationCpuMs": {
          "minimum": 5.2,
          "maximum": 41.9,
          "median": 8.4,
          "percentiles": { "P50": 8.4, "P90": 19.7, "P95": 27.5, "P99": 41.9 },
          "runs": [5.2, 7.1, 8.4, 19.7, 27.5, 41.9]
        },
        "startupMs": {
          "minimum": 210.0,
          "maximum": 260.0,
          "median": 231.5,
          "runs": [210.0, 231.5, 260.0]
        }
      }
    }
  ]
}"#;

    fn metric(name: &str, median: Option<f64>) -> Metric {
        Metric {
            name: name.to_string(),
            minimum: None,
            median,
            maximum: None,
            p50: None,
            p90: None,
            p95: None,
            p99: None,
            runs: Vec::new(),
        }
    }

    fn benchmark(name: &str, metrics: Vec<Metric>) -> Benchmark {
        Benchmark {
            name: name.to_string(),
            class: None,
            test: None,
            metrics,
        }
    }

    #[test]
    fn parses_realistic_benchmark_data() {
        let benchmarks = parse(SAMPLE).expect("sample must parse");
        assert_eq!(benchmarks.len(), 2);

        let sort = &benchmarks[0];
        assert_eq!(sort.name, "sortList");
        assert_eq!(
            sort.class.as_deref(),
            Some("com.example.benchmark.SortBenchmark")
        );
        assert_eq!(sort.test.as_deref(), Some("sortList"));
        assert_eq!(sort.metrics.len(), 1);
        let time = &sort.metrics[0];
        assert_eq!(time.name, "timeNs");
        assert_eq!(time.minimum, Some(1048576.0));
        assert_eq!(time.median, Some(1572864.0));
        assert_eq!(time.maximum, Some(3145728.0));
        assert_eq!(time.p50, None);
        assert_eq!(time.runs, vec![1048576.0, 1572864.0, 3145728.0]);

        let scroll = &benchmarks[1];
        assert_eq!(scroll.name, "scrollFeed");
        assert_eq!(scroll.metrics.len(), 2);
        let frame = &scroll.metrics[0];
        assert_eq!(frame.name, "frameDurationCpuMs");
        assert_eq!(frame.p50, Some(8.4));
        assert_eq!(frame.p90, Some(19.7));
        assert_eq!(frame.p95, Some(27.5));
        assert_eq!(frame.p99, Some(41.9));
        assert_eq!(frame.runs.len(), 6);
        let startup = &scroll.metrics[1];
        assert_eq!(startup.name, "startupMs");
        assert_eq!(startup.median, Some(231.5));
        assert_eq!(startup.p99, None);
    }

    #[test]
    fn parses_integers_and_string_escapes() {
        let json = r#"{"benchmarks":[{"name":"quote \" and \u00e9 \ud83d\ude00","metrics":{"timeNs":{"minimum":1,"median":2,"maximum":3,"runs":[1,2,3]}}}]}"#;
        let benchmarks = parse(json).expect("must parse");
        assert_eq!(benchmarks[0].name, "quote \" and é 😀");
        assert_eq!(benchmarks[0].class, None);
        assert_eq!(benchmarks[0].test, None);
        let time = &benchmarks[0].metrics[0];
        assert_eq!(time.minimum, Some(1.0));
        assert_eq!(time.median, Some(2.0));
        assert_eq!(time.maximum, Some(3.0));
        assert_eq!(time.runs, vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn tolerates_whitespace_and_crlf() {
        let json = "{\r\n  \"benchmarks\": [\r\n    { \"name\": \"x\", \"metrics\": { \"m\": { \"median\": 1.5, \"runs\": [] } } }\r\n  ]\r\n}\r\n";
        let benchmarks = parse(json).expect("must parse");
        assert_eq!(benchmarks.len(), 1);
        assert_eq!(benchmarks[0].metrics[0].median, Some(1.5));
        assert!(benchmarks[0].metrics[0].runs.is_empty());
    }

    #[test]
    fn empty_benchmarks_array_is_ok() {
        assert_eq!(parse("{\"benchmarks\": []}").unwrap(), Vec::new());
        assert_eq!(
            parse(" { \"benchmarks\" : [ ] } ").unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn malformed_json_returns_err() {
        for json in [
            "",
            "   ",
            "{",
            "[]",
            "42",
            "not json",
            "{}",
            r#"{"benchmarks": 3}"#,
            r#"{"benchmarks": [{}]}"#,
            r#"{"benchmarks": [{"name": 3}]}"#,
            r#"{"benchmarks": [{"name": "x", "className": 3}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": []}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": 3}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"median": "fast"}}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"percentiles": 3}}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"percentiles": {"P50": "fast"}}}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"runs": 3}}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"runs": [1, "two"]}}}]}"#,
            r#"{"benchmarks": [{"name": "x", "metrics": {"m": {"minimum": 1e999}}}]}"#,
            r#"{"benchmarks": []} trailing"#,
            r#"{"benchmarks": [{"name": "unterminated}]}"#,
            r#"{"benchmarks": [{"name": "\q"}]}"#,
            r#"{"benchmarks": [{"name": "\ud800"}]}"#,
            r#"{"benchmarks": [1,]}"#,
        ] {
            assert!(parse(json).is_err(), "expected Err for {json:?}");
        }
    }

    #[test]
    fn deeply_nested_json_is_rejected_without_overflow() {
        let nested = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
        assert!(parse(&nested).is_err());
        let json = format!(
            r#"{{"benchmarks": [{{"name": "x", "metrics": {{"m": {{"runs": {nested}}}}}}}]}}"#
        );
        assert!(parse(&json).is_err());
    }

    #[test]
    fn compare_flags_regression_and_improvement() {
        let old = vec![
            benchmark(
                "scrollFeed",
                vec![
                    metric("frameDurationCpuMs", Some(10.0)),
                    metric("startupMs", Some(200.0)),
                ],
            ),
            benchmark("sortList", vec![metric("timeNs", Some(50.0))]),
        ];
        let new = vec![
            benchmark(
                "scrollFeed",
                vec![
                    metric("frameDurationCpuMs", Some(12.0)),
                    metric("startupMs", Some(150.0)),
                ],
            ),
            benchmark("sortList", vec![metric("timeNs", Some(52.0))]),
        ];
        let comparisons = compare(&old, &new);
        assert_eq!(comparisons.len(), 3);

        assert_eq!(comparisons[0].benchmark, "scrollFeed");
        assert_eq!(comparisons[0].metric, "frameDurationCpuMs");
        assert_eq!(comparisons[0].old_median, 10.0);
        assert_eq!(comparisons[0].new_median, 12.0);
        assert!((comparisons[0].delta_percent - 20.0).abs() < 1e-9);
        assert!(comparisons[0].regression);

        assert_eq!(comparisons[1].metric, "startupMs");
        assert!((comparisons[1].delta_percent + 25.0).abs() < 1e-9);
        assert!(!comparisons[1].regression);

        // +4 percent is inside the noise threshold.
        assert!((comparisons[2].delta_percent - 4.0).abs() < 1e-9);
        assert!(!comparisons[2].regression);
    }

    #[test]
    fn compare_threshold_is_strict_and_unmatched_entries_are_skipped() {
        let old = vec![
            benchmark("a", vec![metric("timeNs", Some(100.0))]),
            benchmark("gone", vec![metric("timeNs", Some(10.0))]),
            benchmark("b", vec![metric("timeNs", Some(100.0))]),
            benchmark("c", vec![metric("noMedian", None)]),
        ];
        let new = vec![
            // Exactly +5 percent: not a regression, the threshold is strict.
            benchmark("a", vec![metric("timeNs", Some(105.0))]),
            // Same benchmark, different metric name: no pair.
            benchmark("b", vec![metric("other", Some(1.0))]),
            benchmark("c", vec![metric("noMedian", Some(1.0))]),
            benchmark("d", vec![metric("timeNs", Some(1.0))]),
        ];
        let comparisons = compare(&old, &new);
        assert_eq!(comparisons.len(), 1);
        assert_eq!(comparisons[0].benchmark, "a");
        assert!((comparisons[0].delta_percent - 5.0).abs() < 1e-9);
        assert!(!comparisons[0].regression);
        assert!(compare(&[], &new).is_empty());
        assert!(compare(&old, &[]).is_empty());
    }

    #[test]
    fn format_ms_switches_units_at_one_second() {
        assert_eq!(format_ms(0.0), "0.00 ms");
        assert_eq!(format_ms(12.34), "12.34 ms");
        assert_eq!(format_ms(999.99), "999.99 ms");
        assert_eq!(format_ms(1000.0), "1.00 s");
        assert_eq!(format_ms(1200.0), "1.20 s");
        assert_eq!(format_ms(1234.56), "1.23 s");
        assert_eq!(format_ms(-500.0), "-500.00 ms");
        assert_eq!(format_ms(-1500.0), "-1.50 s");
    }
}
