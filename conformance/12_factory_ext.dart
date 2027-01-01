class Point {
  final int x;
  final int y;
  Point(this.x, this.y);
  factory Point.origin() => Point(0, 0);
  String toString() => 'Point($x,$y)';
}

extension StringShout on String {
  String shout() => '${this.toUpperCase()}!';
}

extension IntDouble on int {
  int doubled() => this * 2;
}

void main() {
  final p = Point.origin();
  print(p);
  print('dart'.shout());
  print(21.doubled());
}
