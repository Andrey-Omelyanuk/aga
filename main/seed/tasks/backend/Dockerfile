FROM rust:1.83-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /app
COPY . .
RUN cargo build --release --locked

FROM alpine:3.21
COPY --from=build /app/target/release/tasks /usr/local/bin/tasks
EXPOSE 3000
CMD ["tasks"]
