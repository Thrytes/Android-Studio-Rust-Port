variable "region" { default = "east" }
resource "example_server" "web" {
 zone = var.region
}
# fake = 1
