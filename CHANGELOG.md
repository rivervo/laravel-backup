# Changelog

All notable changes to this package are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

## 0.6.0 — 2026-12-30

- Requires laravel-rust 0.7 (`laravel-rust = "0.7"`). There is no release of this crate for laravel-rust 0.6; it moves straight from laravel-rust 0.5 to 0.7. The crate uses none of the APIs 0.6 and 0.7 changed (it reads the disks from your filesystem configuration and builds no `S3Disk` itself), so there are no code changes. Applications follow the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.7.0/docs/upgrade.md).
- Dependencies: thiserror 2.0.27, tokio 1.55.1 (lockfile).

## 0.5.0 — 2026-12-24

- Requires laravel-rust 0.5 (`laravel-rust = "0.5"`). No code changes: the crate uses none of the APIs 0.5 changed; see the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.5.0/docs/upgrade.md) for the application side.
- Dependencies: zip 9.10 (#3).

## 0.4.0 — 2026-12-17

- Requires laravel-rust 0.4 (`laravel-rust = "0.4"`). No code changes: the crate uses none of the APIs 0.4 changed; see the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.4.0/docs/upgrade.md) for the application side. Thanks @MElkmeshi, #2.
- Dependencies (lockfile): tokio 1.54.2 (#1).

## 0.3.0 — 2026-12-09

- Requires laravel-rust 0.3 (`laravel-rust = "0.3"`; unified database API without sqlx, CSRF mismatches answered with 403). The crate uses no API that 0.3 changed, so its own code doesn't change; the README and docs name laravel-rust's typed connection options (`PostgresOptions`, `MySqlOptions`, `SqliteOptions`) where they named SQLx's.

## 0.2.0 — 2026-12-04

- Requires laravel-rust 0.2. Its `laravel::db::migrations!` macro is now declared at module level (`laravel::db::migrations!(fn migrations = "...");`), so applications on laravel-rust 0.1 stay on the previous release.

## 0.1.2 — 2026-12-02

- The MongoDB password goes to `mongodump` in a `--config` file instead of the command line, where other users of the machine could read it. This is stricter than spatie/db-dumper, which puts it on the command line. `mongodb_dump_command` still returns the PHP command line.

## 0.1.1 — 2026-12-02

- Exclude `target` (Cargo's build output) from file backups by default, next to `vendor` and `node_modules`.

## 0.1.0 — 2026-12-02

First release.
