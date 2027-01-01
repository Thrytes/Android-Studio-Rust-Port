void main() {
  final nums = [1, 2, 3, 4, 5];
  final doubled = nums.map((x) => x * 2).toList();
  final evens = nums.where((x) => x % 2 == 0).toList();
  final sum = nums.fold(0, (a, b) => a + b);
  print(doubled.join(','));
  print(evens.join(','));
  print(sum);
  final m = {'a': 1, 'b': 2};
  print(m.length);
  print(m.containsKey('a'));
  print(m.containsKey('z'));
}
