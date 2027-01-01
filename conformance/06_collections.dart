void main() {
  final nums = [1, 2, 3];
  print(nums.length);
  final doubled = nums.map((x) => x * 2);
  print(doubled.join(','));
  final user = {'name': 'alice'};
  print(user['name']);
}
