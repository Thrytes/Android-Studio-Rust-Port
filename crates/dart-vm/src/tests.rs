use crate::compiler::compile_source;
use crate::ir::disassemble;
use crate::value::Value;
use crate::vm::{run_source, DebugAction, DebugFrame, DebugHook, Vm};

fn run_stdout(src: &str) -> Vec<String> {
    match run_source(src) {
        Ok(out) => out.stdout,
        Err(e) => panic!("Program failed unexpectedly:\n{e}\nSource:\n{src}"),
    }
}

#[test]
fn value_semantics_truthiness_equality_and_formatting() {
    assert!(Value::Bool(true).is_truthy());
    assert!(!Value::Bool(false).is_truthy());
    assert!(!Value::Int(1).is_truthy());
    assert!(!Value::Int(0).is_truthy());
    assert!(!Value::String("true".to_string()).is_truthy());
    assert!(!Value::Null.is_truthy());
    assert!(!Value::new_list(vec![]).is_truthy());

    assert!(Value::Int(1).dart_eq(&Value::Double(1.0)));
    assert!(Value::Double(2.5).dart_eq(&Value::Double(2.5)));
    assert!(!Value::Int(1).dart_eq(&Value::Bool(true)));
    assert!(!Value::Null.dart_eq(&Value::Bool(false)));
    assert_eq!(Value::Null.to_dart_string(), "null");
    assert_eq!(Value::Double(3.0).to_dart_string(), "3.0");
    assert_eq!(Value::new_list(vec![Value::Int(1), Value::Int(2)]).to_dart_string(), "[1, 2]");
    assert_eq!(Value::Int(42).type_name(), "int");
    assert_eq!(Value::Double(1.5).type_name(), "double");
    assert_eq!(Value::String("hi".into()).type_name(), "String");
}

#[test]
fn arithmetic_bitwise_and_comparisons() {
    let out = run_stdout(
        r#"
void main() {
  print(2 + 3 * 4);
  print((2 + 3) * 4);
  print(7 / 2);
  print(7 ~/ 2);
  print(-7 % 3);
  print(-5);
  print(!false);
  print(~0);
  print(0xFF & 0x0F);
  print(4 | 2);
  print(5 ^ 3);
  print(1 << 4);
  print(16 >> 2);
  print(-1 >>> 60);
  print(1 == 1.0);
  print(1 != 2);
  print(3 < 4 && 4 <= 4 && 5 > 4 && 5 >= 5);
  print(1_000 + 234);
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "14", "20", "3.5", "3", "2", "-5", "true", "-1", "15", "6", "6", "16", "4", "15",
            "true", "true", "true", "1234"
        ]
    );
}

#[test]
fn strings_raw_triple_escapes_and_interpolation() {
    let out = run_stdout(
        r#"
void main() {
  final name = 'Dart';
  final n = 3;
  print('Hello, $name $n!');
  print('sum=${n + 4}, upper=${name.toUpperCase()}');
  print('a' + ' ' + 'b');
  print(r'raw\nstring');
  print("line1\nline2");
  print('''triple
quote''');
  print('dollar=\$ok');
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "Hello, Dart 3!",
            "sum=7, upper=DART",
            "a b",
            r"raw\nstring",
            "line1\nline2",
            "triple\nquote",
            "dollar=$ok",
        ]
    );
}

#[test]
fn short_circuit_logic_null_coalescing_and_ternary() {
    let out = run_stdout(
        r#"
var calls = 0;

bool boom() {
  calls++;
  return true;
}

void main() {
  print(false && boom());
  print(true || boom());
  print(calls);
  print(true && boom());
  print(calls);

  var a = null;
  print(a ?? 'fallback');
  print(a?.length);
  print(a?.toUpperCase());
  a ??= 'assigned';
  print(a);
  print(a?.length);
  print(a?.toUpperCase());
  a ??= 'ignored';
  print(a);

  final x = 10;
  print(x > 5 ? 'big' : 'small');
  print(x < 5 ? 'big' : 'small');
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "false", "true", "0", "true", "1", "fallback", "null", "null", "assigned", "8",
            "ASSIGNED", "assigned", "big", "small"
        ]
    );
}

#[test]
fn variables_compound_assignments_and_inc_dec() {
    let out = run_stdout(
        r#"
void main() {
  var x = 10;
  x += 5;
  x -= 3;
  x *= 2;
  x ~/= 4;
  x %= 4;
  print(x);
  print(x++);
  print(x);
  print(++x);
  print(x--);
  print(--x);

  final list = [10, 20];
  list[0] += 5;
  print(list[0]);
  print(list[1]++);
  print(list[1]);
}
"#,
    );
    assert_eq!(
        out,
        vec!["2", "2", "3", "4", "4", "2", "15", "20", "21"]
    );
}

#[test]
fn control_flow_if_while_dowhile_for_forin_break_continue() {
    let out = run_stdout(
        r#"
void main() {
  var sum = 0;
  for (var i = 0; i < 10; i++) {
    if (i % 2 == 0) continue;
    if (i > 7) break;
    sum += i;
  }
  print(sum);

  var w = 0;
  while (w < 3) {
    w++;
  }
  print(w);

  var d = 0;
  do {
    d++;
  } while (d < 0);
  print(d);

  final items = [10, 20, 30];
  var total = 0;
  for (final x in items) {
    total += x;
  }
  print(total);
}
"#,
    );
    assert_eq!(out, vec!["16", "3", "1", "60"]);
}

#[test]
fn recursion_fib_fact_arrow_and_optional_named_args() {
    let out = run_stdout(
        r#"
int fib(int n) => n <= 1 ? n : fib(n - 1) + fib(n - 2);

int fact(int n) {
  if (n <= 1) return 1;
  return n * fact(n - 1);
}

int addOpt(int a, [int b = 10]) => a + b;

String greet({required String who, String prefix = 'Hi'}) => '$prefix, $who!';

void main() {
  print(fib(10));
  print(fact(6));
  print(addOpt(5));
  print(addOpt(5, 7));
  print(greet(who: 'Rust'));
  print(greet(prefix: 'Hello', who: 'Dart'));
}
"#,
    );
    assert_eq!(
        out,
        vec!["55", "720", "15", "12", "Hi, Rust!", "Hello, Dart!"]
    );
}

#[test]
fn closures_capture_mutable_state_and_loop_cells() {
    let out = run_stdout(
        r#"
Function makeCounter(int start) {
  var count = start;
  return () {
    count++;
    return count;
  };
}

Function makeAdder(int a) => (int b) => (int c) => a + b + c;

void main() {
  final c1 = makeCounter(0);
  final c2 = makeCounter(10);
  print(c1());
  print(c1());
  print(c2());
  print(c1());

  print(makeAdder(1)(2)(3));

  final fns = [];
  for (final x in [10, 20, 30]) {
    fns.add(() => x);
  }
  print('${fns[0]()},${fns[1]()},${fns[2]()}');
}
"#,
    );
    assert_eq!(out, vec!["1", "2", "11", "3", "6", "10,20,30"]);
}

#[test]
fn lists_maps_strings_num_and_math_stdlib() {
    let out = run_stdout(
        r#"
import 'dart:math' as math;

void main() {
  final nums = [1, 2, 3, 4, 5];
  final doubled = nums.where((n) => n % 2 == 0).map((n) => n * 10);
  print(doubled.join('-'));
  print(nums.first);
  print(nums.last);
  print(nums.reversed.join(','));
  print(nums.contains(3));
  nums.add(6);
  print(nums.removeAt(0));
  print(nums.remove(99));
  print(nums.length);
  var acc = 0;
  nums.forEach((n) { acc += n; });
  print(acc);
  nums.clear();
  print(nums.isEmpty);

  final m = {'a': 1, 'b': 2};
  m['c'] = 3;
  print(m['b']);
  print(m.containsKey('c'));
  print(m.keys.join(','));
  print(m.values.join(','));
  print(m.remove('a'));
  print(m.length);
  m.clear();
  print(m.isNotEmpty);

  final s = '  Hello Dart  ';
  print(s.trim().toLowerCase());
  print(s.trim().substring(6, 10));
  print(s.contains('Dart'));
  print(s.trim().startsWith('Hello'));
  print(s.trim().endsWith('Dart'));
  print('a,b,c'.split(',').join('|'));
  print('foo bar foo'.replaceAll('foo', 'baz'));
  print('abcdef'.indexOf('de'));

  print(int.parse('42') + double.parse('0.5'));
  print(math.sqrt(9));
  print(abs(-7));
  print(min(3, 8));
  print(max(3, 8));
  print(pow(2, 10));
  print(math.pi.toStringAsFixed(2));
  print((3.7).floor());
  print((3.2).ceil());
  print((3.6).round());
  print((3.9).toInt());
  print((5).toDouble());
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "20-40",
            "1",
            "5",
            "5,4,3,2,1",
            "true",
            "1",
            "false",
            "5",
            "20",
            "true",
            "2",
            "true",
            "a,b,c",
            "1,2,3",
            "1",
            "2",
            "false",
            "hello dart",
            "Dart",
            "true",
            "true",
            "true",
            "a|b|c",
            "baz bar baz",
            "3",
            "42.5",
            "3.0",
            "7",
            "3",
            "8",
            "1024",
            "3.14",
            "3",
            "4",
            "4",
            "3",
            "5.0",
        ]
    );
}

#[test]
fn classes_this_formals_named_ctors_inheritance_and_super() {
    let out = run_stdout(
        r#"
class Animal {
  final String name;
  Animal(this.name);
  Animal.unknown() : name = 'Unknown';

  String speak() => '$name makes a sound';
}

class Dog extends Animal {
  final String breed;
  Dog(String name, this.breed) : super(name);
  Dog.stray() : breed = 'Mixed', super.unknown();

  String speak() => '${super.speak()} (woof, $breed)';
}

class Counter {
  int value = 0;
  void inc([int by = 1]) {
    value += by;
  }
}

void main() {
  final a = Animal('Cat');
  final d = Dog('Rex', 'Lab');
  final s = Dog.stray();
  final animals = [a, d, s];
  for (final x in animals) {
    print(x.speak());
  }
  print(d is Animal);
  print(d is Dog);
  print(a is! Dog);

  final c = Counter();
  c.inc();
  c.inc(4);
  print(c.value);
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "Cat makes a sound",
            "Rex makes a sound (woof, Lab)",
            "Unknown makes a sound (woof, Mixed)",
            "true",
            "true",
            "true",
            "5",
        ]
    );
}

#[test]
fn try_catch_finally_throw_and_return_through_finally() {
    let out = run_stdout(
        r#"
String boom() {
  throw 'kaboom';
}

int withFinally() {
  try {
    print('in try');
    return 42;
  } finally {
    print('in finally');
  }
}

void main() {
  try {
    boom();
    print('unreachable');
  } catch (e) {
    print('caught: $e');
  } finally {
    print('cleanup');
  }

  print(withFinally());

  try {
    print(10 ~/ 0);
  } catch (e) {
    print('divzero');
  }
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "caught: kaboom",
            "cleanup",
            "in try",
            "in finally",
            "42",
            "divzero",
        ]
    );
}

#[test]
fn unsupported_features_report_clear_compile_errors() {
    let cases = [
        ("import 'package:flutter/material.dart'; void main() {}", "import"),
        ("void main() { final x = ; }", "Syntax error"),
        ("extension type UserId(int v) {}", "extension type"),
        ("void main() async* { yield 1; }", "async*"),
    ];
    for (src, needle) in cases {
        let err = compile_source(src).expect_err(&format!("expected error for: {src}"));
        assert!(
            err.message.to_lowercase().contains(&needle.to_lowercase()),
            "expected '{needle}' in error '{err}' for: {src}"
        );
        assert!(err.line >= 1);
    }
}

#[test]
fn switch_statements_and_expressions() {
    let out = run_stdout(
        r#"
String classify(int n) => switch (n) {
  0 => 'zero',
  1 || 2 => 'small',
  3 => 'three',
  _ => 'many',
};

void main() {
  for (var i = 0; i < 5; i++) {
    switch (i) {
      case 0:
        print('stmt:zero');
        break;
      case 1:
      case 2:
        print('stmt:1or2');
        break;
      case 3:
        print('stmt:three');
      default:
        print('stmt:other');
    }
  }
  print(classify(0));
  print(classify(1));
  print(classify(2));
  print(classify(3));
  print(classify(9));

  // `continue` inside a switch inside a loop targets the loop.
  var sum = 0;
  for (var i = 0; i < 4; i++) {
    switch (i) {
      case 1:
      case 3:
        continue;
      default:
        sum += i;
    }
  }
  print(sum);
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "stmt:zero",
            "stmt:1or2",
            "stmt:1or2",
            "stmt:three",
            "stmt:other",
            "zero",
            "small",
            "small",
            "three",
            "many",
            "2",
        ]
    );
}

#[test]
fn switch_expression_unmatched_throws() {
    let err = run_source(
        r#"
void main() {
  final x = switch (99) {
    1 => 'one',
    2 => 'two',
  };
  print(x);
}
"#,
    )
    .unwrap_err();
    assert!(err.contains("No matching switch expression arm"), "got: {err}");
}

#[test]
fn enums_basic_and_enhanced() {
    let out = run_stdout(
        r#"
enum Color { red, green, blue }

enum Planet {
  mercury(1),
  venus(2),
  earth(3);

  final int order;
  const Planet(this.order);
  String describe() => '$name (#$order)';
}

void main() {
  print(Color.red.index);
  print(Color.green.name);
  print(Color.blue.toString());
  print(Color.values.length);
  print(Color.red == Color.red);
  print(Color.red == Color.blue);
  print(Color.red == Color.values[0]);

  final c = Color.green;
  final label = switch (c) {
    Color.red => 'R',
    Color.green => 'G',
    Color.blue => 'B',
    _ => '?',
  };
  print(label);

  print(Planet.earth.describe());
  print(Planet.values.map((p) => p.name).join(','));
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "0",
            "green",
            "Color.blue",
            "3",
            "true",
            "false",
            "true",
            "G",
            "earth (#3)",
            "mercury,venus,earth",
        ]
    );
}

#[test]
fn mixins_linearization_and_fields() {
    let out = run_stdout(
        r#"
mixin A {
  String who() => 'A';
  String fromA() => 'onlyA';
}

mixin B {
  int count = 0;
  String who() => 'B';
  void bump() { count += 1; }
}

class Base {
  String baseTag() => 'Base';
}

class C extends Base with A, B {
  String own() => 'C';
}

class D extends Base with A, B {
  String who() => 'D';
}

void main() {
  final c = C();
  print(c.who());
  print(c.fromA());
  print(c.baseTag());
  c.bump();
  c.bump();
  print(c.count);
  print(c is A);
  print(c is B);
  print(c is Base);

  final d = D();
  print(d.who());
}
"#,
    );
    assert_eq!(
        out,
        vec!["B", "onlyA", "Base", "2", "true", "true", "true", "D"]
    );
}

#[test]
fn extension_methods_and_getters() {
    let out = run_stdout(
        r#"
class Box {
  final int value;
  Box(this.value);
}

extension StringExt on String {
  String shout() => '${this.toUpperCase()}!';
  int get doubledLen => this.length * 2;
}

extension on int {
  int squared() => this * this;
}

extension BoxExt on Box {
  int tripled() => this.value * 3;
}

void main() {
  print('hi'.shout());
  print('abc'.doubledLen);
  print(7.squared());
  print(Box(4).tripled());
}
"#,
    );
    assert_eq!(out, vec!["HI!", "6", "49", "12"]);
}

#[test]
fn factory_constructors_and_operator_overloading() {
    let out = run_stdout(
        r#"
class Vec {
  final int x;
  final int y;
  Vec(this.x, this.y);

  factory Vec.zero() => Vec(0, 0);
  factory Vec.fromPair(List nums) {
    return Vec(nums[0], nums[1]);
  }

  Vec operator +(Vec other) => Vec(x + other.x, y + other.y);
  Vec operator -(Vec other) => Vec(x - other.x, y - other.y);
  Vec operator *(int s) => Vec(x * s, y * s);
  Vec operator -() => Vec(-x, -y);
  bool operator ==(Object other) => other is Vec && x == other.x && y == other.y;
  String toString() => '($x,$y)';
}

class Grid {
  List data = [0, 0, 0];
  int operator [](int i) => data[i];
  void operator []=(int i, int v) { data[i] = v; }
}

class Base {
  final String tag;
  Base(this.tag);
  factory Base.make(String tag) = Sub;
}

class Sub extends Base {
  Sub(String tag) : super('sub:$tag');
}

void main() {
  final z = Vec.zero();
  final a = Vec.fromPair([2, 3]);
  final b = Vec(4, 1);
  print(z);
  print(a + b);
  print(b - a);
  print(a * 3);
  print(-a);
  print(Vec(2, 3) == a);
  print(a == b);

  final g = Grid();
  g[1] = 42;
  print(g[1]);

  final s = Base.make('ok');
  print(s.tag);
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "(0,0)",
            "(6,4)",
            "(2,-2)",
            "(6,9)",
            "(-2,-3)",
            "true",
            "false",
            "42",
            "sub:ok",
        ]
    );
}

#[test]
fn async_await_future_and_microtask_ordering() {
    let out = run_stdout(
        r#"
Future<int> compute(int x) async {
  return x * 2;
}

Future<int> failing() async {
  throw 'async boom';
}

void main() async {
  final a = await Future.value(10);
  print(a);

  final b = await compute(21);
  print(b);

  final c = await 7;
  print(c);

  final fn = () async => 99;
  print(await fn());

  try {
    await failing();
    print('unreachable');
  } catch (e) {
    print('caught:$e');
  }

  // Cooperative microtask & Future.delayed ordering (no wall-clock sleep).
  Future.delayed(50, () {
    print('d50');
  });
  Future.delayed(Duration(milliseconds: 10), () {
    print('d10');
  });
  Future.value('hello').then((v) => '$v!').then((v) {
    print(v);
  });
  Future.error('bad').catchError((e) {
    print('err:$e');
  });
  print('sync-end');
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "10",
            "42",
            "7",
            "99",
            "caught:async boom",
            "sync-end",
            "hello!",
            "err:bad",
            "d10",
            "d50",
        ]
    );
}

#[test]
fn final_and_const_reassignment_rejected() {
    let compile_fail = [
        "void main() { final x = 1; x = 2; }",
        "void main() { const x = 1; x = 2; }",
        "void main() { final x = 1; x += 1; }",
        "void main() { final x = 1; x++; }",
        "void f(final int x) { x = 3; }",
        "void main() { final x = 1; final f = () { x = 2; }; f(); }",
        "final g = 1; void main() { g = 2; }",
        "void main() { final x; x = 1; x = 2; }",
        "class Foo { final int x = 1; void bad() { x = 2; } }",
    ];
    for src in compile_fail {
        let err = compile_source(src).expect_err(&format!("expected compile error for: {src}"));
        assert!(
            err.message.to_lowercase().contains("final"),
            "expected 'final' in error '{err}' for: {src}"
        );
    }

    // Allowed: single assignment to uninitialized final local, and constructor initialization.
    let ok = run_stdout(
        r#"
class Pair {
  final int a;
  final int b;
  Pair(this.a, int v) : b = v;
}
void main() {
  final x;
  x = 5;
  final p = Pair(x, 9);
  print('${p.a},${p.b}');
}
"#,
    );
    assert_eq!(ok, vec!["5,9"]);

    // Runtime rejection of final field reassignment outside constructor.
    let rt_err = run_source(
        r#"
class Foo { final int x = 1; }
void main() {
  final f = Foo();
  f.x = 2;
}
"#,
    )
    .unwrap_err();
    assert!(rt_err.contains("final field"), "got: {rt_err}");

    let enum_err = run_source(
        r#"
enum Color { red, green }
void main() {
  Color.red = Color.green;
}
"#,
    )
    .unwrap_err();
    assert!(enum_err.contains("final field"), "got: {enum_err}");

    let enum_idx_err = run_source(
        r#"
enum Color { red, green }
void main() {
  Color.red.index = 9;
}
"#,
    )
    .unwrap_err();
    assert!(enum_idx_err.contains("final field"), "got: {enum_idx_err}");
}

#[test]
fn collect_garbage_breaks_cycles_and_preserves_live_objects() {
    let src = r#"
class Node {
  var next = null;
  var tag = '';
  Node(this.tag);
}

var liveRoot = null;

void makeCycles() {
  // Instance cycle
  var a = Node('a');
  var b = Node('b');
  a.next = b;
  b.next = a;

  // List self-cycle
  var list = [];
  list.add(list);

  // Map self-cycle
  var map = {};
  map['self'] = map;

  // Closure self-cycle via captured mutable cell
  var fn = null;
  fn = () => fn;
  fn();
}

void main() {
  liveRoot = Node('alive');
  liveRoot.next = liveRoot;
  makeCycles();
  print(liveRoot.tag);
  print(liveRoot.next.tag);
}
"#;
    let prog = compile_source(src).unwrap();
    let mut vm = Vm::new(prog);
    vm.run().unwrap();
    assert_eq!(vm.take_stdout(), vec!["alive", "alive"]);

    let reclaimed = vm.collect_garbage();
    assert!(
        reclaimed >= 4,
        "expected cyclic instances/list/map/closure to be reclaimed, got {reclaimed}"
    );
    // Live cyclic graph must still be intact and untouched after GC.
    let second = vm.collect_garbage();
    assert_eq!(second, 0, "expected 0 objects reclaimed on second GC pass");
}

#[test]
fn disassembler_outputs_globals_classes_and_bytecode() {
    let src = r#"
var g = 1;
class Foo {
  int x;
  Foo(this.x);
  int getX() => x;
}
void main() {
  final f = Foo(g);
  print(f.getX());
}
"#;
    let prog = compile_source(src).unwrap();
    let text = disassemble(&prog);
    assert!(text.contains("== globals"));
    assert!(text.contains("== classes"));
    assert!(text.contains("class Foo"));
    assert!(text.contains("main"));
    assert!(text.contains("line "));
}

struct RecordingHook {
    breakpoint_line: u32,
    events: Vec<(u32, String, Vec<(String, String)>)>,
    step_budget: usize,
}

impl DebugHook for RecordingHook {
    fn on_instruction(&mut self, line: u32, func: &str, frames: &[DebugFrame]) -> DebugAction {
        let locals = frames
            .first()
            .map(|f| {
                f.locals
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_dart_string()))
                    .collect()
            })
            .unwrap_or_default();
        if line == self.breakpoint_line || self.step_budget > 0 {
            self.events.push((line, func.to_string(), locals));
            if self.step_budget > 0 {
                self.step_budget -= 1;
                return DebugAction::StepOver;
            }
            self.step_budget = 2;
            return DebugAction::StepOver;
        }
        DebugAction::Continue
    }
}

#[test]
fn debug_hook_breakpoint_stepping_and_locals_inspection() {
    let src = r#"void main() {
  var a = 10;
  var b = 20;
  var sum = a + b;
  print(sum);
}
"#;
    let program = compile_source(src).unwrap();
    let mut vm = Vm::new(program);
    let mut hook = RecordingHook {
        breakpoint_line: 3,
        events: Vec::new(),
        step_budget: 0,
    };
    let events_check = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let events_clone = std::rc::Rc::clone(&events_check);

    struct SharedHook {
        inner: RecordingHook,
        sink: std::rc::Rc<std::cell::RefCell<Vec<(u32, String, Vec<(String, String)>)>>>,
    }
    impl DebugHook for SharedHook {
        fn on_instruction(&mut self, line: u32, func: &str, frames: &[DebugFrame]) -> DebugAction {
            let action = self.inner.on_instruction(line, func, frames);
            *self.sink.borrow_mut() = self.inner.events.clone();
            action
        }
    }

    let _ = &mut hook;
    vm.set_debug_hook(Box::new(SharedHook {
        inner: hook,
        sink: events_clone,
    }));
    vm.run().unwrap();
    assert_eq!(vm.take_stdout(), vec!["30"]);

    let events = events_check.borrow();
    assert!(events.len() >= 2, "expected breakpoint + stepped lines, got {events:?}");
    assert_eq!(events[0].0, 3);
    assert_eq!(events[0].1, "main");
    assert!(
        events[0].2.iter().any(|(k, v)| k == "a" && v == "10"),
        "expected local 'a' == 10 at line 3, got {:?}",
        events[0].2
    );
}

#[test]
fn runtime_guards_step_limit_and_stack_overflow() {
    let inf = "void main() { while (true) {} }";
    let prog = compile_source(inf).unwrap();
    let mut vm = Vm::new(prog);
    vm.set_max_steps(500);
    let err = vm.run().unwrap_err();
    assert!(err.message.contains("Execution limit"), "got: {err}");

    let rec = "int f(int n) => f(n + 1); void main() { f(0); }";
    let prog = compile_source(rec).unwrap();
    let mut vm = Vm::new(prog);
    vm.set_max_call_depth(32);
    let err = vm.run().unwrap_err();
    assert!(err.message.contains("StackOverflowError"), "got: {err}");
    assert!(!err.stack_trace.is_empty());
}

#[test]
fn extended_collection_methods_match_dart_semantics() {
    let out = run_stdout(
        r#"
void main() {
  final nums = [1, 2, 3, 4, 5];
  print(nums.fold(0, (a, b) => a + b));
  print(nums.reduce((a, b) => a + b));
  print(nums.any((x) => x == 3));
  print(nums.every((x) => x > 0));
  print(nums.firstWhere((x) => x > 3));
  print(nums.indexWhere((x) => x == 4));
  print(nums.contains(2));
  print(nums.indexOf(5));
  print(nums.sublist(1, 4).join(','));
  print(nums.take(2).join(','));
  print(nums.skip(3).join(','));
  final m = {'a': 1, 'b': 2};
  print(m.containsValue(2));
  print(m.containsValue(9));
  var sum = 0;
  m.forEach((k, v) { sum += v; });
  print(sum);
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "15", "15", "true", "true", "4", "3", "true", "4", "2,3,4", "1,2", "4,5", "true",
            "false", "3"
        ]
    );
}

#[test]
fn dart_math_convert_and_future_wait_work() {
    let out = run_stdout(
        r#"
import 'dart:math' as math;
import 'dart:convert';
import 'dart:async';

Future<void> main() async {
  print(math.pi.toStringAsFixed(4));
  print(math.e.toStringAsFixed(4));
  print(math.sin(0).toStringAsFixed(2));
  print(math.cos(0).toStringAsFixed(2));
  print(math.exp(0).toInt());
  print(math.log(math.e).toStringAsFixed(2));
  print(math.atan2(0, 1).toStringAsFixed(2));

  final data = {'name': 'Rust Studio', 'version': 1, 'ok': true};
  final encoded = jsonEncode(data);
  print(encoded);
  final decoded = jsonDecode(encoded);
  print(decoded['name']);
  print(decoded['version']);
  print(decoded['ok']);

  final bytes = utf8.encode('Hi!');
  final b64 = base64Encode(bytes);
  print(b64);
  print(utf8.decode(base64Decode(b64)));

  final results = await Future.wait<int>([
    Future.value(10),
    Future.value(20),
    Future.value(12),
  ]);
  print(results.fold<int>(0, (a, b) => a + b));
}
"#,
    );
    assert_eq!(
        out,
        vec![
            "3.1416",
            "2.7183",
            "0.00",
            "1.00",
            "1",
            "1.00",
            "0.00",
            r#"{"name":"Rust Studio","version":1,"ok":true}"#,
            "Rust Studio",
            "1",
            "true",
            "SGkh",
            "Hi!",
            "42",
        ]
    );
}
