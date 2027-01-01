let
  greet = name: "Hello \${name}";
  version = "1.0";
in { inherit greet version; }
