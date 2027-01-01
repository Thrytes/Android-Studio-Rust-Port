void main() {
  var sum = 0;
  for (var i = 1; i <= 4; i++) {
    sum += i;
  }
  print(sum);
  if (sum % 2 == 0) {
    print('even');
  } else {
    print('odd');
  }
  print('done');
}
