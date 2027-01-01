import 'dart:math' as math;
import 'dart:convert';

void main() {
  print(math.pi.toStringAsFixed(4));
  print(math.e.toStringAsFixed(4));
  print(math.sin(0).toStringAsFixed(2));
  print(math.cos(0).toStringAsFixed(2));
  print(math.sqrt(16).toInt());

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
}
