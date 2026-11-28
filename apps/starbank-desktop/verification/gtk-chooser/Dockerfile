FROM docker.io/library/ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends \
    gcc libc6-dev pkg-config libgtk-3-dev=3.24.41-4ubuntu1.3 \
    libgtk-3-0t64=3.24.41-4ubuntu1.3 xvfb xdotool dbus-daemon xauth fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
