import 'dart:async';

Future<void> main() async {
  final results = await Future.wait<int>([
    Future.value(10),
    Future.value(20),
    Future.value(12),
  ]);
  print(results.fold<int>(0, (a, b) => a + b));
}
