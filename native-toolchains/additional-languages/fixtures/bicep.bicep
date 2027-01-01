param location string = resourceGroup().location
var prefix = 'Hello'
resource storage 'Microsoft.Storage/storageAccounts@2023-01-01' = {
  name: 'storage'
}
output greeting string = '\${prefix} \${location}'
