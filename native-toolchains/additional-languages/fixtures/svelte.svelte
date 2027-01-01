<script>
  export let name = "café";
  $: greeting = "Hello " + name;
</script>
<h1>{greeting}</h1>
