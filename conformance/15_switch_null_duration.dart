String classify(int x) {
  return switch (x) {
    0 => 'zero',
    1 => 'one',
    _ => 'many',
  };
}

void main() {
  print(classify(0));
  print(classify(1));
  print(classify(9));
  String? maybe = null;
  print(maybe ?? 'fallback');
  maybe = 'present';
  print(maybe ?? 'fallback');
  final d = Duration(seconds: 2, milliseconds: 500);
  print(d.inMilliseconds);
  print(d.inSeconds);
}
