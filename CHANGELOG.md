# Changelog

All notable changes to this package are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

## 0.2.0 — 2026-12-04

- Requires laravel-rust 0.2. Its `laravel::db::migrations!` macro is now declared at module level (`laravel::db::migrations!(fn migrations = "...");`), so applications on laravel-rust 0.1 stay on the previous release.

## 0.1.2 — 2026-12-02

- The MongoDB password goes to `mongodump` in a `--config` file instead of the command line, where other users of the machine could read it. This is stricter than spatie/db-dumper, which puts it on the command line. `mongodb_dump_command` still returns the PHP command line.

## 0.1.1 — 2026-12-02

- Exclude `target` (Cargo's build output) from file backups by default, next to `vendor` and `node_modules`.

## 0.1.0 — 2026-12-02

First release.
