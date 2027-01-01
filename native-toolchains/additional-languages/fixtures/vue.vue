<script setup>
const greeting = ref("café");
function greet(name) { return greeting.value + name; }
</script>
<template><div>{{ greet("world") }}</div></template>
