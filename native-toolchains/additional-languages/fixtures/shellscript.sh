#!/usr/bin/env bash

export APP_NAME=widget

greet() {
  local message="hello"
  echo "$message"
}

function deploy {
  greet
}
