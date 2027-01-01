terraform {
  required_version = ">= 1.0"
}

variable "region" {
  type = string
}

resource "aws_instance" "web" {
  ami = "ami-123"
  instance_type = "t3.micro"
}

output "url" {
  value = "http://example.com"
}
