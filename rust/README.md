# AGDownloader in Rust

Rust version of [AGDownloader](../README.md). It has the same options, saves the files in the same places and shares the
saved token with the Go version, so both can be used with the same directory.

## Building

You need [Rust](https://rustup.rs) 1.88 or later:

```bash
cd rust
cargo build --release
./target/release/AGDownloader --help
```

## How the token is obtained

It looks strange, but it is how Moodle works. Don't simplify it without testing a real login:

1. `browser.rs` opens Chrome and waits for the `MoodleSessionag` cookie. Aula Global also sets that cookie before logging
   in, so it is only accepted when the page is not a login one. Without Chrome, the user has to paste the cookie.
2. `cookies.rs` requests `launch.php` with the cookie, and Moodle redirects to `moodlemobile://token=...`. That is not a
   web page, so the request **fails**, and the token is read from the text of that error. The Go HTTP client creates that
   error by itself. Here the redirects are followed by hand to create the same one.
3. The token is the second field of the decoded text, `siteid:::token`, which can have a third `:::privatetoken` field.

## Tests

```bash
cargo test                # Uses local servers
cargo test -- --ignored   # Logs in to a fake Aula Global using the installed Chrome
```
