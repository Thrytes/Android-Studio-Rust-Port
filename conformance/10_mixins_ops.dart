mixin Labelled {
  String label() => 'item';
}

class Vec with Labelled {
  final int x;
  final int y;
  Vec(this.x, this.y);

  Vec operator +(Vec other) => Vec(x + other.x, y + other.y);
  Vec operator *(int s) => Vec(x * s, y * s);
  Vec operator -() => Vec(-x, -y);
  bool operator ==(Object other) => other is Vec && x == other.x && y == other.y;
  String toString() => '(${x},${y})';
}

void main() {
  final a = Vec(1, 2);
  final b = Vec(3, 4);
  print(a.label());
  print(a + b);
  print(a * 3);
  print(-a);
  print(Vec(1, 2) == a);
}
