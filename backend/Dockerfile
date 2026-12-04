FROM rust:1.100.1-trixie AS build
WORKDIR /build

RUN apt-get update \
    && apt-get install -y --no-install-recommends bzip2 \
    && rm -rf /var/lib/apt/lists/*

COPY scripts/download_models.sh scripts/
RUN bash scripts/download_models.sh

COPY Cargo.* ./
COPY src/ src/
COPY tools/ tools/
RUN cargo build --release --bin recap-backend

FROM debian:trixie-slim
WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libgomp1 libstdc++6 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /build/target/release/recap-backend /usr/local/bin/recap-backend
COPY --from=build /build/models/ ./models/

USER 65534:65534
EXPOSE 10000
CMD ["/usr/local/bin/recap-backend"]
