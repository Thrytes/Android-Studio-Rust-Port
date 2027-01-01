//! Core `dart:core`, `dart:math`, and `dart:convert` standard library subset.

use std::f64::consts::{E, LN_10, LN_2, LOG10_E, LOG2_E, PI, SQRT_2};

use crate::value::Value;

/// Register top-level stdlib globals (`print`, `dart:math`, and `dart:convert` functions/constants).
pub fn register_globals(globals: &mut std::collections::HashMap<String, Value>) {
    for name in [
        "print",
        "sqrt",
        "abs",
        "min",
        "max",
        "pow",
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "atan2",
        "exp",
        "log",
        "jsonEncode",
        "jsonDecode",
        "base64Encode",
        "base64Decode",
    ] {
        globals.insert(name.to_string(), Value::NativeFn(name.to_string()));
    }
    globals.insert("pi".to_string(), Value::Double(PI));
    globals.insert("e".to_string(), Value::Double(E));
    globals.insert("ln2".to_string(), Value::Double(LN_2));
    globals.insert("ln10".to_string(), Value::Double(LN_10));
    globals.insert("log2e".to_string(), Value::Double(LOG2_E));
    globals.insert("log10e".to_string(), Value::Double(LOG10_E));
    globals.insert("sqrt2".to_string(), Value::Double(SQRT_2));
    globals.insert("sqrt1_2".to_string(), Value::Double(std::f64::consts::FRAC_1_SQRT_2));
}

/// Invoke a top-level native function.
pub fn call_native(
    name: &str,
    args: &[Value],
    stdout: &mut Vec<String>,
) -> Result<Value, String> {
    match name {
        "print" => {
            if args.is_empty() {
                stdout.push(String::new());
            } else {
                stdout.push(args[0].to_dart_string());
            }
            Ok(Value::Null)
        }
        "int.parse" => {
            let s = expect_string(args, 0, "int.parse")?;
            let trimmed = s.trim();
            if let Some(hex) = trimmed
                .strip_prefix("0x")
                .or_else(|| trimmed.strip_prefix("0X"))
            {
                i64::from_str_radix(hex, 16)
                    .map(Value::Int)
                    .map_err(|_| format!("FormatException: Invalid radix-16 number '{s}'"))
            } else {
                trimmed
                    .parse::<i64>()
                    .map(Value::Int)
                    .map_err(|_| format!("FormatException: Invalid integer '{s}'"))
            }
        }
        "double.parse" => {
            let s = expect_string(args, 0, "double.parse")?;
            s.trim()
                .parse::<f64>()
                .map(Value::Double)
                .map_err(|_| format!("FormatException: Invalid double '{s}'"))
        }
        "sqrt" => {
            let x = expect_num(args, 0, "sqrt")?;
            Ok(Value::Double(x.sqrt()))
        }
        "sin" => Ok(Value::Double(expect_num(args, 0, "sin")?.sin())),
        "cos" => Ok(Value::Double(expect_num(args, 0, "cos")?.cos())),
        "tan" => Ok(Value::Double(expect_num(args, 0, "tan")?.tan())),
        "asin" => Ok(Value::Double(expect_num(args, 0, "asin")?.asin())),
        "acos" => Ok(Value::Double(expect_num(args, 0, "acos")?.acos())),
        "atan" => Ok(Value::Double(expect_num(args, 0, "atan")?.atan())),
        "atan2" => {
            let y = expect_num(args, 0, "atan2")?;
            let x = expect_num(args, 1, "atan2")?;
            Ok(Value::Double(y.atan2(x)))
        }
        "exp" => Ok(Value::Double(expect_num(args, 0, "exp")?.exp())),
        "log" => Ok(Value::Double(expect_num(args, 0, "log")?.ln())),
        "jsonEncode" => {
            let val = args
                .first()
                .ok_or_else(|| "jsonEncode() expects 1 argument".to_string())?;
            Ok(Value::String(encode_json(val)?))
        }
        "jsonDecode" => {
            let s = expect_string(args, 0, "jsonDecode")?;
            decode_json(s)
        }
        "base64Encode" => {
            let list = match args.first() {
                Some(Value::List(rc)) => rc.borrow().clone(),
                Some(other) => {
                    return Err(format!(
                        "base64Encode() expects List<int>, got {}",
                        other.type_name()
                    ))
                }
                None => return Err("base64Encode() expects 1 argument".to_string()),
            };
            let mut bytes = Vec::with_capacity(list.len());
            for item in list {
                match item {
                    Value::Int(n) => bytes.push((n & 0xFF) as u8),
                    other => {
                        return Err(format!(
                            "base64Encode() elements must be int, got {}",
                            other.type_name()
                        ))
                    }
                }
            }
            Ok(Value::String(base64_encode(&bytes)))
        }
        "base64Decode" => {
            let s = expect_string(args, 0, "base64Decode")?;
            let bytes = base64_decode(s)?;
            Ok(Value::new_list(
                bytes.into_iter().map(|b| Value::Int(b as i64)).collect(),
            ))
        }
        "utf8.encode" => {
            let s = expect_string(args, 0, "utf8.encode")?;
            Ok(Value::new_list(
                s.as_bytes().iter().map(|&b| Value::Int(b as i64)).collect(),
            ))
        }
        "utf8.decode" => {
            let list = match args.first() {
                Some(Value::List(rc)) => rc.borrow().clone(),
                Some(other) => {
                    return Err(format!(
                        "utf8.decode() expects List<int>, got {}",
                        other.type_name()
                    ))
                }
                None => return Err("utf8.decode() expects 1 argument".to_string()),
            };
            let mut bytes = Vec::with_capacity(list.len());
            for item in list {
                match item {
                    Value::Int(n) if (0..=255).contains(&n) => bytes.push(n as u8),
                    _ => return Err("utf8.decode() byte out of range (0..255)".to_string()),
                }
            }
            String::from_utf8(bytes)
                .map(Value::String)
                .map_err(|e| format!("FormatException: Invalid UTF-8: {e}"))
        }
        "abs" => match args.first() {
            Some(Value::Int(n)) => Ok(Value::Int(n.wrapping_abs())),
            Some(Value::Double(d)) => Ok(Value::Double(d.abs())),
            Some(other) => Err(format!("abs() expects num, got {}", other.type_name())),
            None => Err("abs() expects 1 argument".to_string()),
        },
        "min" => {
            if args.len() != 2 {
                return Err("min() expects 2 arguments".to_string());
            }
            match (&args[0], &args[1]) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Int((*a).min(*b))),
                (a, b) => {
                    let fa = a
                        .as_f64()
                        .ok_or_else(|| format!("min() expects num, got {}", a.type_name()))?;
                    let fb = b
                        .as_f64()
                        .ok_or_else(|| format!("min() expects num, got {}", b.type_name()))?;
                    Ok(Value::Double(fa.min(fb)))
                }
            }
        }
        "max" => {
            if args.len() != 2 {
                return Err("max() expects 2 arguments".to_string());
            }
            match (&args[0], &args[1]) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Int((*a).max(*b))),
                (a, b) => {
                    let fa = a
                        .as_f64()
                        .ok_or_else(|| format!("max() expects num, got {}", a.type_name()))?;
                    let fb = b
                        .as_f64()
                        .ok_or_else(|| format!("max() expects num, got {}", b.type_name()))?;
                    Ok(Value::Double(fa.max(fb)))
                }
            }
        }
        "pow" => {
            if args.len() != 2 {
                return Err("pow() expects 2 arguments".to_string());
            }
            match (&args[0], &args[1]) {
                (Value::Int(a), Value::Int(b)) if *b >= 0 => {
                    if let Ok(exp) = u32::try_from(*b) {
                        if let Some(res) = a.checked_pow(exp) {
                            return Ok(Value::Int(res));
                        }
                    }
                    Ok(Value::Double((*a as f64).powf(*b as f64)))
                }
                (a, b) => {
                    let fa = a
                        .as_f64()
                        .ok_or_else(|| format!("pow() expects num, got {}", a.type_name()))?;
                    let fb = b
                        .as_f64()
                        .ok_or_else(|| format!("pow() expects num, got {}", b.type_name()))?;
                    Ok(Value::Double(fa.powf(fb)))
                }
            }
        }
        other => Err(format!("Unknown native function '{other}'")),
    }
}

/// Property getter on primitive/built-in values (`String`, `List`, `Map`, `num`, etc.).
/// Returns `Ok(Some(val))` if handled, `Ok(None)` if not a built-in property.
pub fn get_builtin_property(receiver: &Value, prop: &str) -> Result<Option<Value>, String> {
    match receiver {
        Value::String(s) => Ok(match prop {
            "length" => Some(Value::Int(s.chars().count() as i64)),
            "isEmpty" => Some(Value::Bool(s.is_empty())),
            "isNotEmpty" => Some(Value::Bool(!s.is_empty())),
            _ => None,
        }),
        Value::List(rc) => {
            let list = rc.borrow();
            match prop {
                "length" => Ok(Some(Value::Int(list.len() as i64))),
                "isEmpty" => Ok(Some(Value::Bool(list.is_empty()))),
                "isNotEmpty" => Ok(Some(Value::Bool(!list.is_empty()))),
                "first" => list
                    .first()
                    .cloned()
                    .map(Some)
                    .ok_or_else(|| "StateError: No element in empty list".to_string()),
                "last" => list
                    .last()
                    .cloned()
                    .map(Some)
                    .ok_or_else(|| "StateError: No element in empty list".to_string()),
                "reversed" => {
                    let mut rev = list.clone();
                    rev.reverse();
                    Ok(Some(Value::new_list(rev)))
                }
                _ => Ok(None),
            }
        }
        Value::Map(rc) => {
            let map = rc.borrow();
            Ok(match prop {
                "length" => Some(Value::Int(map.len() as i64)),
                "isEmpty" => Some(Value::Bool(map.is_empty())),
                "isNotEmpty" => Some(Value::Bool(!map.is_empty())),
                "keys" => Some(Value::new_list(map.iter().map(|(k, _)| k.clone()).collect())),
                "values" => Some(Value::new_list(map.iter().map(|(_, v)| v.clone()).collect())),
                _ => None,
            })
        }
        _ => Ok(None),
    }
}

/// Call a built-in method on `String`, `List`, `Map`, `int`, `double`, `bool`, or `Null`.
/// `invoke_cb` lets higher-order methods (`map`, `where`, `forEach`) call Dart closures.
pub fn call_builtin_method<F>(
    receiver: &Value,
    method: &str,
    args: &[Value],
    mut invoke_cb: F,
) -> Result<Option<Value>, String>
where
    F: FnMut(&Value, Vec<Value>) -> Result<Value, String>,
{
    if method == "toString" && args.is_empty() {
        return Ok(Some(Value::String(receiver.to_dart_string())));
    }

    match receiver {
        Value::String(s) => match call_string_method(s, method, args) {
            Some(res) => res.map(Some),
            None => Ok(None),
        },
        Value::List(rc) => match method {
            "add" => {
                let val = args
                    .first()
                    .cloned()
                    .ok_or_else(|| "List.add() expects 1 argument".to_string())?;
                rc.borrow_mut().push(val);
                Ok(Some(Value::Null))
            }
            "removeAt" => {
                let idx = expect_int(args, 0, "List.removeAt")?;
                let mut list = rc.borrow_mut();
                if idx < 0 || (idx as usize) >= list.len() {
                    return Err(format!("RangeError: index {idx} out of range (len {})", list.len()));
                }
                Ok(Some(list.remove(idx as usize)))
            }
            "remove" => {
                let target = args
                    .first()
                    .ok_or_else(|| "List.remove() expects 1 argument".to_string())?;
                let mut list = rc.borrow_mut();
                if let Some(pos) = list.iter().position(|v| v.dart_eq(target)) {
                    list.remove(pos);
                    Ok(Some(Value::Bool(true)))
                } else {
                    Ok(Some(Value::Bool(false)))
                }
            }
            "clear" => {
                rc.borrow_mut().clear();
                Ok(Some(Value::Null))
            }
            "contains" => {
                let target = args
                    .first()
                    .ok_or_else(|| "List.contains() expects 1 argument".to_string())?;
                Ok(Some(Value::Bool(
                    rc.borrow().iter().any(|v| v.dart_eq(target)),
                )))
            }
            "join" => {
                let sep = match args.first() {
                    Some(v) => v.to_dart_string(),
                    None => String::new(),
                };
                let joined = rc
                    .borrow()
                    .iter()
                    .map(Value::to_dart_string)
                    .collect::<Vec<_>>()
                    .join(&sep);
                Ok(Some(Value::String(joined)))
            }
            "map" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.map() expects a callback".to_string())?;
                let snapshot = rc.borrow().clone();
                let mut out = Vec::with_capacity(snapshot.len());
                for item in snapshot {
                    out.push(invoke_cb(cb, vec![item])?);
                }
                Ok(Some(Value::new_list(out)))
            }
            "where" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.where() expects a callback".to_string())?;
                let snapshot = rc.borrow().clone();
                let mut out = Vec::new();
                for item in snapshot {
                    let keep = invoke_cb(cb, vec![item.clone()])?;
                    if !matches!(keep, Value::Bool(_)) {
                        return Err(format!(
                            "List.where() predicate must return bool, got {}",
                            keep.type_name()
                        ));
                    }
                    if keep.is_truthy() {
                        out.push(item);
                    }
                }
                Ok(Some(Value::new_list(out)))
            }
            "forEach" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.forEach() expects a callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for item in snapshot {
                    invoke_cb(cb, vec![item])?;
                }
                Ok(Some(Value::Null))
            }
            "fold" => {
                let initial = args
                    .first()
                    .cloned()
                    .ok_or_else(|| "List.fold() expects (initialValue, combine)".to_string())?;
                let cb = args
                    .get(1)
                    .ok_or_else(|| "List.fold() expects (initialValue, combine)".to_string())?;
                let snapshot = rc.borrow().clone();
                let mut acc = initial;
                for item in snapshot {
                    acc = invoke_cb(cb, vec![acc, item])?;
                }
                Ok(Some(acc))
            }
            "reduce" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.reduce() expects a combine callback".to_string())?;
                let snapshot = rc.borrow().clone();
                let mut iter = snapshot.into_iter();
                let mut acc = iter
                    .next()
                    .ok_or_else(|| "StateError: No element".to_string())?;
                for item in iter {
                    acc = invoke_cb(cb, vec![acc, item])?;
                }
                Ok(Some(acc))
            }
            "any" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.any() expects a predicate callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for item in snapshot {
                    let res = invoke_cb(cb, vec![item])?;
                    if !matches!(res, Value::Bool(_)) {
                        return Err(format!(
                            "List.any() predicate must return bool, got {}",
                            res.type_name()
                        ));
                    }
                    if res.is_truthy() {
                        return Ok(Some(Value::Bool(true)));
                    }
                }
                Ok(Some(Value::Bool(false)))
            }
            "every" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.every() expects a predicate callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for item in snapshot {
                    let res = invoke_cb(cb, vec![item])?;
                    if !matches!(res, Value::Bool(_)) {
                        return Err(format!(
                            "List.every() predicate must return bool, got {}",
                            res.type_name()
                        ));
                    }
                    if !res.is_truthy() {
                        return Ok(Some(Value::Bool(false)));
                    }
                }
                Ok(Some(Value::Bool(true)))
            }
            "firstWhere" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.firstWhere() expects a predicate callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for item in snapshot {
                    let keep = invoke_cb(cb, vec![item.clone()])?;
                    if keep.is_truthy() {
                        return Ok(Some(item));
                    }
                }
                Err("StateError: No element".to_string())
            }
            "indexWhere" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "List.indexWhere() expects a predicate callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for (i, item) in snapshot.into_iter().enumerate() {
                    let keep = invoke_cb(cb, vec![item])?;
                    if keep.is_truthy() {
                        return Ok(Some(Value::Int(i as i64)));
                    }
                }
                Ok(Some(Value::Int(-1)))
            }
            "indexOf" => {
                let target = args
                    .first()
                    .ok_or_else(|| "List.indexOf() expects 1 argument".to_string())?;
                let idx = rc
                    .borrow()
                    .iter()
                    .position(|v| v.dart_eq(target))
                    .map(|i| i as i64)
                    .unwrap_or(-1);
                Ok(Some(Value::Int(idx)))
            }
            "sublist" => {
                let start = expect_int(args, 0, "List.sublist")?;
                let list = rc.borrow();
                let len = list.len();
                let s = start.max(0) as usize;
                let e = match args.get(1) {
                    Some(Value::Int(n)) => (*n).max(0) as usize,
                    None => len,
                    Some(other) => {
                        return Err(format!(
                            "List.sublist() end must be int, got {}",
                            other.type_name()
                        ))
                    }
                };
                if s > len || e > len || s > e {
                    return Err(format!("RangeError: Invalid value: {s}..{e} (len {len})"));
                }
                Ok(Some(Value::new_list(list[s..e].to_vec())))
            }
            "take" => {
                let n = expect_int(args, 0, "List.take")?;
                if n < 0 {
                    return Err(format!("RangeError: must be non-negative, got {n}"));
                }
                let list = rc.borrow();
                let end = (n as usize).min(list.len());
                Ok(Some(Value::new_list(list[..end].to_vec())))
            }
            "skip" => {
                let n = expect_int(args, 0, "List.skip")?;
                if n < 0 {
                    return Err(format!("RangeError: must be non-negative, got {n}"));
                }
                let list = rc.borrow();
                let start = (n as usize).min(list.len());
                Ok(Some(Value::new_list(list[start..].to_vec())))
            }
            "toList" => Ok(Some(Value::new_list(rc.borrow().clone()))),
            _ => Ok(None),
        },
        Value::Map(rc) => match method {
            "containsKey" => {
                let key = args
                    .first()
                    .ok_or_else(|| "Map.containsKey() expects 1 argument".to_string())?;
                Ok(Some(Value::Bool(
                    rc.borrow().iter().any(|(k, _)| k.dart_eq(key)),
                )))
            }
            "containsValue" => {
                let val = args
                    .first()
                    .ok_or_else(|| "Map.containsValue() expects 1 argument".to_string())?;
                Ok(Some(Value::Bool(
                    rc.borrow().iter().any(|(_, v)| v.dart_eq(val)),
                )))
            }
            "forEach" => {
                let cb = args
                    .first()
                    .ok_or_else(|| "Map.forEach() expects a callback".to_string())?;
                let snapshot = rc.borrow().clone();
                for (k, v) in snapshot {
                    invoke_cb(cb, vec![k, v])?;
                }
                Ok(Some(Value::Null))
            }
            "remove" => {
                let key = args
                    .first()
                    .ok_or_else(|| "Map.remove() expects 1 argument".to_string())?;
                let mut map = rc.borrow_mut();
                if let Some(pos) = map.iter().position(|(k, _)| k.dart_eq(key)) {
                    Ok(Some(map.remove(pos).1))
                } else {
                    Ok(Some(Value::Null))
                }
            }
            "clear" => {
                rc.borrow_mut().clear();
                Ok(Some(Value::Null))
            }
            _ => Ok(None),
        },
        Value::Int(n) => match call_num_method(Value::Int(*n), method, args) {
            Some(res) => res.map(Some),
            None => Ok(None),
        },
        Value::Double(d) => match call_num_method(Value::Double(*d), method, args) {
            Some(res) => res.map(Some),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn call_string_method(s: &str, method: &str, args: &[Value]) -> Option<Result<Value, String>> {
    match method {
        "toUpperCase" => Some(Ok(Value::String(s.to_uppercase()))),
        "toLowerCase" => Some(Ok(Value::String(s.to_lowercase()))),
        "trim" => Some(Ok(Value::String(s.trim().to_string()))),
        "substring" => Some((|| {
            let start = expect_int(args, 0, "String.substring")?;
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i64;
            let end = if args.len() >= 2 {
                expect_int(args, 1, "String.substring")?
            } else {
                len
            };
            if start < 0 || end < start || end > len {
                return Err(format!(
                    "RangeError: substring({start}, {end}) out of range for length {len}"
                ));
            }
            let slice: String = chars[start as usize..end as usize].iter().collect();
            Ok(Value::String(slice))
        })()),
        "contains" => Some((|| {
            let needle = expect_string(args, 0, "String.contains")?;
            Ok(Value::Bool(s.contains(needle)))
        })()),
        "startsWith" => Some((|| {
            let prefix = expect_string(args, 0, "String.startsWith")?;
            Ok(Value::Bool(s.starts_with(prefix)))
        })()),
        "endsWith" => Some((|| {
            let suffix = expect_string(args, 0, "String.endsWith")?;
            Ok(Value::Bool(s.ends_with(suffix)))
        })()),
        "split" => Some((|| {
            let pat = expect_string(args, 0, "String.split")?;
            let parts = if pat.is_empty() {
                s.chars().map(|c| Value::String(c.to_string())).collect()
            } else {
                s.split(pat).map(|p| Value::String(p.to_string())).collect()
            };
            Ok(Value::new_list(parts))
        })()),
        "replaceAll" => Some((|| {
            let from = expect_string(args, 0, "String.replaceAll")?;
            let to = expect_string(args, 1, "String.replaceAll")?;
            Ok(Value::String(s.replace(from, to)))
        })()),
        "indexOf" => Some((|| {
            let needle = expect_string(args, 0, "String.indexOf")?;
            let start = if args.len() >= 2 {
                expect_int(args, 1, "String.indexOf")?.max(0) as usize
            } else {
                0
            };
            let byte_start = s
                .char_indices()
                .nth(start)
                .map(|(b, _)| b)
                .unwrap_or(s.len());
            if let Some(rel) = s[byte_start..].find(needle) {
                let char_idx = s[..byte_start + rel].chars().count();
                Ok(Value::Int(char_idx as i64))
            } else {
                Ok(Value::Int(-1))
            }
        })()),
        _ => None,
    }
}

fn call_num_method(val: Value, method: &str, args: &[Value]) -> Option<Result<Value, String>> {
    match method {
        "abs" => Some(Ok(match val {
            Value::Int(n) => Value::Int(n.wrapping_abs()),
            Value::Double(d) => Value::Double(d.abs()),
            _ => unreachable!(),
        })),
        "round" => Some(Ok(match val {
            Value::Int(n) => Value::Int(n),
            Value::Double(d) => Value::Int(d.round() as i64),
            _ => unreachable!(),
        })),
        "floor" => Some(Ok(match val {
            Value::Int(n) => Value::Int(n),
            Value::Double(d) => Value::Int(d.floor() as i64),
            _ => unreachable!(),
        })),
        "ceil" => Some(Ok(match val {
            Value::Int(n) => Value::Int(n),
            Value::Double(d) => Value::Int(d.ceil() as i64),
            _ => unreachable!(),
        })),
        "toInt" => Some(Ok(match val {
            Value::Int(n) => Value::Int(n),
            Value::Double(d) => Value::Int(d.trunc() as i64),
            _ => unreachable!(),
        })),
        "toDouble" => Some(Ok(match val {
            Value::Int(n) => Value::Double(n as f64),
            Value::Double(d) => Value::Double(d),
            _ => unreachable!(),
        })),
        "toStringAsFixed" => Some((|| {
            let digits = expect_int(args, 0, "num.toStringAsFixed")?;
            if !(0..=20).contains(&digits) {
                return Err(format!("RangeError: fractionDigits must be 0..20, got {digits}"));
            }
            let num = val.as_f64().unwrap_or(0.0);
            Ok(Value::String(format!("{:.*}", digits as usize, num)))
        })()),
        _ => None,
    }
}

fn expect_string<'a>(args: &'a [Value], idx: usize, fn_name: &str) -> Result<&'a str, String> {
    match args.get(idx) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(other) => Err(format!(
            "{fn_name}() arg {idx} expects String, got {}",
            other.type_name()
        )),
        None => Err(format!("{fn_name}() missing argument {idx}")),
    }
}

fn expect_int(args: &[Value], idx: usize, fn_name: &str) -> Result<i64, String> {
    match args.get(idx) {
        Some(Value::Int(n)) => Ok(*n),
        Some(other) => Err(format!(
            "{fn_name}() arg {idx} expects int, got {}",
            other.type_name()
        )),
        None => Err(format!("{fn_name}() missing argument {idx}")),
    }
}

fn expect_num(args: &[Value], idx: usize, fn_name: &str) -> Result<f64, String> {
    match args.get(idx) {
        Some(v) => v
            .as_f64()
            .ok_or_else(|| format!("{fn_name}() arg {idx} expects num, got {}", v.type_name())),
        None => Err(format!("{fn_name}() missing argument {idx}")),
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust JSON codec (dart:convert subset)
// ---------------------------------------------------------------------------

fn encode_json(val: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_json(val, &mut out)?;
    Ok(out)
}

fn write_json(val: &Value, out: &mut String) -> Result<(), String> {
    match val {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Double(d) => {
            if !d.is_finite() {
                return Err("JsonUnsupportedObjectError: non-finite double".to_string());
            }
            out.push_str(&crate::value::format_dart_double(*d));
        }
        Value::String(s) => {
            out.push('"');
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\x08' => out.push_str("\\b"),
                    '\x0c' => out.push_str("\\f"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        Value::List(rc) => {
            out.push('[');
            let list = rc.borrow();
            for (i, item) in list.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out)?;
            }
            out.push(']');
        }
        Value::Map(rc) => {
            out.push('{');
            let map = rc.borrow();
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match k {
                    Value::String(s) => write_json(&Value::String(s.clone()), out)?,
                    _ => {
                        return Err(format!(
                            "JsonUnsupportedObjectError: Map keys must be String, got {}",
                            k.type_name()
                        ))
                    }
                }
                out.push(':');
                write_json(v, out)?;
            }
            out.push('}');
        }
        other => {
            return Err(format!(
                "JsonUnsupportedObjectError: Converting object of type {} to encodable failed",
                other.type_name()
            ))
        }
    }
    Ok(())
}

fn decode_json(input: &str) -> Result<Value, String> {
    let mut p = JsonDec {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = p.parse_value(0)?;
    p.skip_ws();
    if p.pos < p.bytes.len() {
        return Err(format!(
            "FormatException: Unexpected character at offset {}",
            p.pos
        ));
    }
    Ok(val)
}

struct JsonDec<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonDec<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 64 {
            return Err("FormatException: JSON nesting too deep".to_string());
        }
        self.skip_ws();
        let &b = self
            .bytes
            .get(self.pos)
            .ok_or_else(|| "FormatException: Unexpected end of JSON input".to_string())?;
        match b {
            b'n' if self.bytes[self.pos..].starts_with(b"null") => {
                self.pos += 4;
                Ok(Value::Null)
            }
            b't' if self.bytes[self.pos..].starts_with(b"true") => {
                self.pos += 4;
                Ok(Value::Bool(true))
            }
            b'f' if self.bytes[self.pos..].starts_with(b"false") => {
                self.pos += 5;
                Ok(Value::Bool(false))
            }
            b'"' => self.parse_string().map(Value::String),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!(
                "FormatException: Unexpected character '{}' at offset {}",
                b as char, self.pos
            )),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| "FormatException: Unterminated escape".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'u' => {
                        if self.pos + 4 > self.bytes.len() {
                            return Err("FormatException: Short \\u escape".to_string());
                        }
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                            .map_err(|_| "FormatException: Invalid \\u escape".to_string())?;
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| "FormatException: Invalid \\u hex".to_string())?;
                        self.pos += 4;
                        let ch = char::from_u32(code)
                            .ok_or_else(|| "FormatException: Invalid unicode scalar".to_string())?;
                        out.push(ch);
                    }
                    _ => return Err("FormatException: Unknown JSON escape".to_string()),
                }
            } else {
                let start = self.pos - 1;
                let rest = std::str::from_utf8(&self.bytes[start..])
                    .map_err(|_| "FormatException: Invalid UTF-8 in JSON".to_string())?;
                let ch = rest
                    .chars()
                    .next()
                    .ok_or_else(|| "FormatException: Unexpected EOF".to_string())?;
                out.push(ch);
                self.pos = start + ch.len_utf8();
            }
        }
        Err("FormatException: Unterminated JSON string".to_string())
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let mut is_float = false;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' || b == b'e' || b == b'E' || b == b'+' || b == b'-' {
                if matches!(b, b'.' | b'e' | b'E') {
                    is_float = true;
                }
                self.pos += 1;
            } else {
                break;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "FormatException: Invalid number".to_string())?;
        if is_float {
            slice
                .parse::<f64>()
                .map(Value::Double)
                .map_err(|_| format!("FormatException: Invalid double '{slice}'"))
        } else {
            slice
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| format!("FormatException: Invalid integer '{slice}'"))
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Value::new_list(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::new_list(items));
                }
                _ => return Err("FormatException: Expected ',' or ']' in JSON array".to_string()),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Value::new_map(entries));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err("FormatException: Expected string key in JSON object".to_string());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err("FormatException: Expected ':' in JSON object".to_string());
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((Value::String(key), val));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::new_map(entries));
                }
                _ => return Err("FormatException: Expected ',' or '}' in JSON object".to_string()),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust Base64 codec (dart:convert subset)
// ---------------------------------------------------------------------------

const B64_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_CHARS[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_CHARS[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_CHARS[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_CHARS[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_val(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as u32),
        b'a'..=b'z' => Some((b - b'a' + 26) as u32),
        b'0'..=b'9' => Some((b - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .collect();
    if clean.len() % 4 != 0 {
        return Err("FormatException: Invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.chunks_exact(4) {
        let a = base64_val(chunk[0])
            .ok_or_else(|| "FormatException: Invalid base64 character".to_string())?;
        let b = base64_val(chunk[1])
            .ok_or_else(|| "FormatException: Invalid base64 character".to_string())?;
        let c = if chunk[2] == b'=' {
            None
        } else {
            Some(
                base64_val(chunk[2])
                    .ok_or_else(|| "FormatException: Invalid base64 character".to_string())?,
            )
        };
        let d = if chunk[3] == b'=' {
            None
        } else {
            Some(
                base64_val(chunk[3])
                    .ok_or_else(|| "FormatException: Invalid base64 character".to_string())?,
            )
        };
        let n = (a << 18) | (b << 12) | (c.unwrap_or(0) << 6) | d.unwrap_or(0);
        out.push(((n >> 16) & 0xFF) as u8);
        if c.is_some() {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if d.is_some() {
            out.push((n & 0xFF) as u8);
        }
    }
    Ok(out)
}
