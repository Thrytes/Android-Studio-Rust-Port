Future<int> doubleAsync(int x) async {
  return x * 2;
}

void main() async {
  final v = await Future.value(10);
  final d = await doubleAsync(v);
  print(d);
  Future.delayed(Duration(milliseconds: 20), () {
    print('later');
  });
  Future.delayed(Duration(milliseconds: 5), () {
    print('sooner');
  });
  print('now');
}
