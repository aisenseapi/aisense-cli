# aisense

The AI SENSE command line. `aisense tunnel` gives a service on your own machine a temporary public address, so a
webhook can reach it while you work on it. It needs no account.

```sh
aisense tunnel 3000 --path /hooks/demo --public --once
```

```text
Connecting...
AI SENSE Tunnel
Local        http://127.0.0.1:3000/hooks/demo
Public link  https://aisense-k7mx92.tunneltest.net/hooks/demo
Access       Anyone with the link, POST only
Expires      in 60 minutes, or press Ctrl+C to stop
Report       https://tunneltest.net/report
```

The address passes calls to one path on one port, until its time is up, its calls are used or you press Ctrl+C. Then
it is closed, and the same address is never opened again.

Leave out `--public`, and a caller needs a key. The program writes it to a file you name, and the caller sends it as
`Authorization: Bearer` with the key after it:

```sh
aisense tunnel 3000 --path /events --max-requests 10 --ttl 30m --visitor-key-file visitor.key
```

| Option | Meaning |
|---|---|
| `<port>` | The port of your service on 127.0.0.1, from 1024 to 65535 |
| `--path` | The one path that can be called. No query, no dot segments. The default is `/` |
| `--public` | Anyone with the link may call the path. Without it a caller needs the visitor key |
| `--visitor-key-file FILE` | Where the visitor key of a private tunnel is written, as a new file. The file goes when the tunnel ends |
| `--once` | Close after one delivered call |
| `--max-requests N` | Close after N calls, 1 to 10000. The default is 1000 |
| `--ttl` | How long the tunnel lives, one minute to 24 hours: `90s`, `15m`, `2h`. The default is `60m` |
| `--mode` | `webhook`, which is the default. `preview` is refused: the page preview is not built |

Git Bash on Windows turns a word that begins with a slash into a place on the disk. Put `MSYS_NO_PATHCONV=1` before the
command there. PowerShell and the command prompt leave the path as it is.

## What a call can carry

A call is a POST with a body of up to 1 000 000 bytes: JSON in any form, `application/x-www-form-urlencoded`,
`text/plain` or `application/octet-stream`. The headers a sender signs and describes its webhooks with reach your
service, so it can check who sent them. `src/headers.txt` lists them by sender, among them Stripe, GitHub, GitLab,
Shopify, Slack, Discord, Linear, Twilio, PayPal and all who use Standard Webhooks. Other headers and cookies stay out.

The answer of your service goes back with its status and up to 5 000 000 bytes. JSON is passed on as JSON, and
everything else as plain text, HTML with it, so no one can show a web page from a tunnel's address. A redirect is not
passed on.

## What the program holds to

- **One target.** The port and path are chosen at the keyboard. Every call from the service is checked against them
  again before anything goes to the port: the method, the exact path, the headers that may pass and the size. A call
  for anything else is answered with an error and reaches nothing.
- **Three keys, made here.** The owner, connector and visitor keys are 32 random bytes each. Only their SHA-256 goes
  into the request for a tunnel. No key is printed or written to a log.
- **One host for the connector key.** The answer to the request has to name exactly the tunnel asked for, at
  `wss://connect.tunneltest.net/v1/<id>`, or nothing connects.
- **Nothing shown before ready.** The public link is printed only after the service has said `ready` for this tunnel
  and this deadline.
- **No redirect, no proxy, no second try.** The call to your service is sent once. A redirect from it is neither
  followed nor passed on.
- **No reconnect.** A tunnel that has lost its connection is ended, and you start a new one.
- **A stop cleans up.** Ctrl+C is heard from before the tunnel is asked for, also while it connects and while a large
  answer is being sent. The visitor key file is removed, the service is asked to end the tunnel, and the program says
  so. Closing the terminal window on Windows, a service manager's stop and a shutdown are the same wish. A second
  Ctrl+C ends the program at once. A program that is killed leaves its key file, and its tunnel is ended by the
  service when the connection is gone. A hangup on Linux and macOS is left alone, so `nohup` keeps its meaning.

## Building and testing

With Rust 1.88 or later:

```sh
cargo build --release
cargo test
```

The program is then `target/release/aisense`, and `aisense.exe` on Windows.

`build.sh` makes what is given out: it tests the program, builds it, packs it with its licenses into `dist/` and tries
what comes out of the archive. The workflow `build` runs it on Linux, Windows and macOS. The program for Linux needs no
library of the machine, the one for macOS is for both kinds of Mac, and the one for Windows needs no Visual C++ package.

```sh
bash build.sh windows-x64 x86_64-pc-windows-msvc
```

`try-live.py` opens two private tunnels through the live service and sends made-up content through them, on Linux or
macOS. The workflow `live` does that with the programs of a build.

The `lab` feature is for a test chain on one machine: `AISENSE_TUNNEL_LAB_API` and `AISENSE_TUNNEL_LAB_CONNECT` then
name loopback for the API and the connect host, without TLS. A build without the feature ignores both, and a test
holds it to that. A release is built without it.

| File | What it is |
|---|---|
| `src/main.rs` | The command line |
| `src/relay.rs` | A tunnel from start to stop: the request, the socket, the calls and the end |
| `src/control.rs` | The calls to the API, and the check of the answer before anything connects |
| `src/forward.rs` | One call to your service, read under a limit |
| `src/local.rs` | The rules for what may reach the port |
| `src/headers.rs`, `src/headers.txt` | The headers and the kinds of body that may, and whose each header is |
| `src/stop.rs` | The wish to stop, heard by one listener for the whole run |
| `src/keys.rs` | The keys and their verifiers |
| `licenses.mjs` | Gathers the license texts of the packages the program is compiled from |
| `build.sh` | Builds, tests and packs the program |
| `try-live.py` | Tries the program against the live service |

## License

aisense is under the MIT license, see `LICENSE`.

The packages it is compiled from have their own licenses. Their texts are in `vendor/THIRD-PARTY-LICENSES.txt`, and
`aisense licenses` prints them. After a change of `Cargo.lock`, `node licenses.mjs` writes the file anew from the
packages cargo has fetched.
