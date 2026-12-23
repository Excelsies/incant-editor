# Build and test environment: the compiler, formatter and linter, nothing else.
FROM ubuntu:26.04
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends rustc cargo rust-clippy rustfmt gcc libc6-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
