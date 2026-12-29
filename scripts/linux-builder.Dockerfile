# The oldest system the Linux package runs on; what is built here also runs on newer ones (ADR 0115).
FROM ubuntu:22.04
RUN apt-get update -q \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
    build-essential ca-certificates curl dpkg-dev git libgtk-4-dev nasm pkg-config python3 \
 && curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
WORKDIR /src
